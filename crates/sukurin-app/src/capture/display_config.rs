//! The monitor layout from GNOME's `org.gnome.Mutter.DisplayConfig`, in the
//! pixels the portal screenshot comes in. GNOME renders a whole-desktop
//! screenshot at the largest monitor scale, so a 1920x1080 monitor beside a
//! 2x one occupies 3840x2160 of the image. Xwayland's RandR rounds that scale
//! up to an integer and GPUI's `wl_output` geometry rounds it too, so neither
//! places a 1.5x monitor where the image has it.

use anyhow::{Context as _, Result, anyhow};
use std::collections::HashMap;
use sukurin_core::{Display, RectPx};
use zbus::zvariant::OwnedValue;

type Props = HashMap<String, OwnedValue>;
type MonitorId = (String, String, String, String);
type Mode = (String, i32, i32, f64, f64, Vec<f64>, Props);
type Head = (MonitorId, Vec<Mode>, Props);
type Logical = (i32, i32, f64, u32, bool, Vec<MonitorId>, Props);
type State = (u32, Vec<Head>, Vec<Logical>, Props);

/// A monitor as GNOME lays it out: its part of the whole-desktop screenshot,
/// and the logical size and scale a fullscreen window on it is configured with.
#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub display: Display,
    pub logical: (u32, u32),
    pub scale: f32,
}

/// Every logical monitor, in whole-desktop screenshot pixels.
pub async fn monitors() -> Result<Vec<Monitor>> {
    let conn = zbus::Connection::session().await?;
    let reply = conn
        .call_method(
            Some("org.gnome.Mutter.DisplayConfig"),
            "/org/gnome/Mutter/DisplayConfig",
            Some("org.gnome.Mutter.DisplayConfig"),
            "GetCurrentState",
            &(),
        )
        .await
        .context("org.gnome.Mutter.DisplayConfig.GetCurrentState")?;
    let (_, monitors, logical, _): State = reply.body().deserialize().context("DisplayConfig state")?;
    let sizes = monitors
        .into_iter()
        .filter_map(|(id, modes, _)| {
            let current = modes.iter().find(|m| m.6.get("is-current").is_some_and(|v| bool::try_from(v).unwrap_or(false)));
            current.or(modes.first()).map(|m| (id.0.clone(), (m.1 as u32, m.2 as u32)))
        })
        .collect();
    let logical: Vec<(i32, i32, f64, u32, Vec<String>)> = logical
        .into_iter()
        .map(|(x, y, scale, transform, _, ids, _)| (x, y, scale, transform, ids.into_iter().map(|id| id.0).collect()))
        .collect();
    layout(&logical, &sizes)
}

/// Logical monitors (position, scale, transform, connectors) and each
/// connector's mode in physical pixels, laid out at the largest scale: the
/// geometry of the portal's screenshot.
///
/// Coordinates are normalized to the bounding box top-left so monitors placed
/// to the left of or above `(0, 0)` still map cleanly into the portal image.
/// Rotated transforms (90°/270°, odd transform values) swap width and height.
fn layout(logical: &[(i32, i32, f64, u32, Vec<String>)], sizes: &HashMap<String, (u32, u32)>) -> Result<Vec<Monitor>> {
    let stage = logical.iter().map(|l| l.2).fold(1.0f64, f64::max);
    let min_x = logical.iter().map(|l| l.0).min().unwrap_or(0);
    let min_y = logical.iter().map(|l| l.1).min().unwrap_or(0);
    logical
        .iter()
        .map(|(x, y, scale, transform, connectors)| {
            let name = connectors.first().ok_or_else(|| anyhow!("logical monitor without a connector"))?;
            let (raw_w, raw_h) = *sizes.get(name).ok_or_else(|| anyhow!("no mode for {name}"))?;
            // Mutter transform: 0=normal, 1=90°, 2=180°, 3=270°, 4=flipped, 5=90°+flip, 6=180°+flip, 7=270°+flip.
            let (w, h) = if transform % 2 == 1 { (raw_h, raw_w) } else { (raw_w, raw_h) };
            let (lw, lh) = ((w as f64 / scale).round() as u32, (h as f64 / scale).round() as u32);
            let to_stage = |v: u32| (v as f64 * stage).round() as u32;
            let rel_x = (*x - min_x).max(0) as u32;
            let rel_y = (*y - min_y).max(0) as u32;
            let rect = RectPx::new(to_stage(rel_x) as i32, to_stage(rel_y) as i32, to_stage(lw), to_stage(lh));
            Ok(Monitor { display: Display { rect, scale: stage as f32, name: name.clone() }, logical: (lw, lh), scale: *scale as f32 })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sizes() -> HashMap<String, (u32, u32)> {
        HashMap::from([("DP-1".to_string(), (2560, 1440)), ("HDMI-1".to_string(), (1920, 1080))])
    }

    #[test]
    fn unscaled_monitors_keep_their_pixels() {
        let m = layout(&[(0, 0, 1.0, 0, vec!["DP-1".into()]), (2560, 0, 1.0, 0, vec!["HDMI-1".into()])], &sizes()).unwrap();
        assert_eq!(m[0].display.rect, RectPx::new(0, 0, 2560, 1440));
        assert_eq!(m[1].display.rect, RectPx::new(2560, 0, 1920, 1080));
        assert_eq!((m[0].display.scale, m[1].display.scale), (1.0, 1.0));
        assert_eq!((m[1].logical, m[1].scale), ((1920, 1080), 1.0));
    }

    #[test]
    fn a_2x_monitor_doubles_its_unscaled_neighbour() {
        let m = layout(&[(0, 0, 2.0, 0, vec!["DP-1".into()]), (1280, 0, 1.0, 0, vec!["HDMI-1".into()])], &sizes()).unwrap();
        assert_eq!(m[0].display.rect, RectPx::new(0, 0, 2560, 1440));
        assert_eq!(m[1].display.rect, RectPx::new(2560, 0, 3840, 2160));
        assert_eq!(m[1].display.scale, 2.0);
        assert_eq!((m[0].logical, m[0].scale), ((1280, 720), 2.0));
        assert_eq!((m[1].logical, m[1].scale), ((1920, 1080), 1.0));
    }

    #[test]
    fn a_fractional_monitor_sets_the_stage_scale() {
        let m = layout(&[(0, 0, 1.0, 0, vec!["DP-1".into()]), (2560, 0, 1.5, 0, vec!["HDMI-1".into()])], &sizes()).unwrap();
        assert_eq!(m[0].display.rect, RectPx::new(0, 0, 3840, 2160));
        assert_eq!(m[1].display.rect, RectPx::new(3840, 0, 1920, 1080));
        assert_eq!(m[0].display.scale, 1.5);
        assert_eq!((m[1].logical, m[1].scale), ((1280, 720), 1.5));
    }

    #[test]
    fn negative_monitor_origins_normalise_into_the_portal_image() {
        let m = layout(&[(-1920, 0, 1.0, 0, vec!["HDMI-1".into()]), (0, 0, 1.0, 0, vec!["DP-1".into()])], &sizes()).unwrap();
        assert_eq!(m[0].display.rect, RectPx::new(0, 0, 1920, 1080));
        assert_eq!(m[1].display.rect, RectPx::new(1920, 0, 2560, 1440));
    }

    #[test]
    fn rotated_portrait_monitors_swap_dimensions() {
        let m = layout(&[(0, 0, 1.0, 0, vec!["DP-1".into()]), (2560, 0, 1.0, 1, vec!["HDMI-1".into()])], &sizes()).unwrap();
        assert_eq!(m[1].display.rect, RectPx::new(2560, 0, 1080, 1920));
        assert_eq!(m[1].logical, (1080, 1920));
    }
}
