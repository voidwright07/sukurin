//! Screenshots through the desktop portal, the one screen grab a Wayland
//! session lets an ordinary app make. GNOME answers a silent request only
//! with a stored permission ("Allow Apps to Take Screenshots?"); an
//! interactive one runs the desktop's own picker and needs no permission.

use anyhow::{Context as _, Result, anyhow};
use ashpd::WindowIdentifier;
use ashpd::desktop::screenshot::Screenshot;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};
use sukurin_core::Bitmap;

/// Raw window and display handles captured on the UI thread so a portal
/// request running on a background thread can attach its dialog to a live
/// Sukurin window via `xdg-foreign` (Wayland) or XID (X11).
#[derive(Clone, Copy)]
pub struct RawHandles {
    window: RawWindowHandle,
    display: Option<RawDisplayHandle>,
}

// Safety: only used to call `WindowIdentifier::from_raw_handle` immediately
// while the GPUI window and Wayland/X11 display are alive.
unsafe impl Send for RawHandles {}

impl RawHandles {
    pub fn from_window(window: &gpui_kit::Window) -> Option<Self> {
        let wh = HasWindowHandle::window_handle(window).ok()?.as_raw();
        let dh = HasDisplayHandle::display_handle(window).ok().map(|d| d.as_raw());
        Some(Self { window: wh, display: dh })
    }

    pub fn into_identifier(self) -> Option<WindowIdentifier> {
        smol::block_on(WindowIdentifier::from_raw_handle(&self.window, self.display.as_ref()))
    }
}

/// One portal request without a parent window.
pub async fn screenshot(interactive: bool) -> Result<Option<Bitmap>> {
    screenshot_for(interactive, false, None).await
}

/// One portal request, optionally attached to a parent window (`identifier`).
/// The future resolves when the portal answers, so a permission dialog or the
/// picker is waited out inside it: run it off the main thread. `None` means the
/// portal handed back no screenshot: the user cancelled, the desktop refused a
/// silent one, or its picker returned nothing.
pub async fn screenshot_for(
    interactive: bool,
    modal: bool,
    identifier: Option<WindowIdentifier>,
) -> Result<Option<Bitmap>> {
    let asked = SystemTime::now();
    let request = Screenshot::request()
        .identifier(identifier)
        .interactive(interactive)
        .modal(modal)
        .send()
        .await
        .with_context(|| format!("portal screenshot (interactive {interactive})"))?;
    let shot = match request.response() {
        Ok(shot) => shot,
        Err(ashpd::Error::Response(why)) => {
            log::info!("portal screenshot (interactive {interactive}) returned nothing: {why}");
            return Ok(None);
        }
        Err(e) => return Err(anyhow!("portal screenshot (interactive {interactive}): {e}")),
    };
    let path = file_path(shot.uri().as_str())?;
    let img = image::open(&path).with_context(|| format!("reading {}", path.display()))?.to_rgba8();
    // A silent request leaves the desktop's working file where the user keeps
    // pictures; it is ours only if it appeared for this request. What the
    // picker returns may be a screenshot the desktop saved for the user, so it stays.
    let fresh = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t + Duration::from_secs(2) >= asked);
    if interactive {
        log::debug!("picker screenshot left in place: {}", path.display());
    } else if fresh {
        match std::fs::remove_file(&path) {
            Ok(()) => log::debug!("removed portal screenshot {}", path.display()),
            Err(e) => log::warn!("could not remove portal screenshot {}: {e}", path.display()),
        }
    } else {
        log::info!("portal returned an older file, kept: {}", path.display());
    }
    let (w, h) = img.dimensions();
    Ok(Some(Bitmap::from_rgba(w, h, img.into_raw())))
}

fn file_path(uri: &str) -> Result<PathBuf> {
    url::Url::parse(uri)
        .ok()
        .and_then(|u| u.to_file_path().ok())
        .ok_or_else(|| anyhow!("portal returned a screenshot that is not a local file: {uri}"))
}
