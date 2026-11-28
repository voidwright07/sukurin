//! The desktop portal knows a host app by the systemd scope its process runs
//! in, `app-<launcher>-<app>-<n>.scope`, and GNOME grants screenshot
//! permission to that app. Started by a launcher or a terminal, Sukurin
//! inherits their scope and GNOME sees Albert or the terminal asking, so at
//! startup Sukurin moves itself into a scope of its own, as GNOME does for the
//! apps it launches.

use anyhow::{Context as _, Result, anyhow};
use ashpd::zbus;
use ashpd::zbus::zvariant::Value;

pub const APP: &str = "sukurin";

/// Makes this process the app `sukurin` in the eyes of the portal, unless it
/// already is. Returns the scope it now runs in.
pub fn adopt() -> Result<String> {
    let cgroup = std::fs::read_to_string("/proc/self/cgroup").context("reading /proc/self/cgroup")?;
    if let Some(scope) = own_scope(&cgroup) {
        return Ok(scope.to_string());
    }
    let name = format!("app-{APP}-{}.scope", std::process::id());
    smol::block_on(start_scope(&name)).with_context(|| format!("moving into {name}"))?;
    // StartTransientUnit only queues the job that moves this process. The
    // portal names an app once per connection, at first contact, so Sukurin
    // must be in its scope before anything talks to the portal.
    for _ in 0..200 {
        let cgroup = std::fs::read_to_string("/proc/self/cgroup").context("reading /proc/self/cgroup")?;
        if let Some(scope) = own_scope(&cgroup) {
            return Ok(scope.to_string());
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Err(anyhow!("systemd accepted {name} but the process is still in {}", current_unit()))
}

/// The systemd unit this process runs in right now, for diagnostics.
pub fn current_unit() -> String {
    std::fs::read_to_string("/proc/self/cgroup")
        .ok()
        .and_then(|c| cgroup_unit(&c).map(str::to_string))
        .unwrap_or_else(|| "an unknown unit".into())
}

/// Whether this process currently runs inside its own Sukurin systemd unit.
pub fn in_own_scope() -> bool {
    std::fs::read_to_string("/proc/self/cgroup")
        .ok()
        .is_some_and(|c| own_scope(&c).is_some())
}

/// The app IDs `xdg-desktop-portal` may key Sukurin under in PermissionStore.
/// Always starts with `sukurin`. If systemd scope adoption failed or an older
/// portal keyed host apps under the empty string, those candidates follow.
pub fn portal_app_ids() -> Vec<String> {
    let mut ids = vec![APP.to_string()];
    if let Ok(cgroup) = std::fs::read_to_string("/proc/self/cgroup")
        && let Some(parsed) = app_id_from_cgroup(&cgroup)
        && !ids.iter().any(|existing| existing == parsed)
    {
        ids.push(parsed.to_string());
    }
    ids.push(String::new());
    ids
}

/// Human-friendly name for the active desktop environment (e.g. "GNOME", "KDE",
/// or "your desktop").
pub fn desktop_name() -> &'static str {
    let raw = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    desktop_name_from(&raw)
}

pub fn is_gnome() -> bool {
    desktop_name() == "GNOME"
}

fn desktop_name_from(xdg_current_desktop: &str) -> &'static str {
    for part in xdg_current_desktop.split(':') {
        let lower = part.trim().to_ascii_lowercase();
        if lower.contains("gnome") || lower.contains("ubuntu") {
            return "GNOME";
        }
        if lower.contains("kde") || lower.contains("plasma") {
            return "KDE";
        }
        if lower.contains("hyprland") {
            return "Hyprland";
        }
        if lower.contains("sway") {
            return "Sway";
        }
        if lower.contains("cosmic") {
            return "COSMIC";
        }
    }
    "your desktop"
}

fn cgroup_unit(cgroup: &str) -> Option<&str> {
    cgroup
        .lines()
        .find_map(|l| l.strip_prefix("0::"))
        .map(|p| p.trim().rsplit('/').next().unwrap_or(""))
        .filter(|u| !u.is_empty())
}

/// The scope or service of the cgroup listing when it is already Sukurin's own,
/// however the launcher spelled it (`app-sukurin-7.scope`,
/// `app-gnome-sukurin-7.scope`, `app-sukurin@7.service`).
fn own_scope(cgroup: &str) -> Option<&str> {
    let unit = cgroup_unit(cgroup)?;
    let app = app_id_from_unit(unit)?;
    (app == APP || app.ends_with(&format!("-{APP}"))).then_some(unit)
}

/// Extracts the application stem from a systemd `app-*.scope` or `app-*@.service` unit.
fn app_id_from_cgroup(cgroup: &str) -> Option<&str> {
    app_id_from_unit(cgroup_unit(cgroup)?)
}

fn app_id_from_unit(unit: &str) -> Option<&str> {
    let rest = unit.strip_prefix("app-")?;
    let stem = if let Some(body) = rest.strip_suffix(".scope") {
        body.rsplit_once('-')?.0
    } else if let Some(body) = rest.strip_suffix(".service") {
        body.split_once('@').map(|(s, _)| s).unwrap_or(body)
    } else {
        return None;
    };
    (!stem.is_empty()).then_some(stem)
}

async fn start_scope(name: &str) -> Result<()> {
    let conn = zbus::Connection::session().await?;
    let pids = vec![std::process::id()];
    let full_props: Vec<(&str, Value)> = vec![
        ("PIDs", Value::from(pids.clone())),
        ("Slice", Value::from("app.slice")),
        ("Description", Value::from("Sukurin")),
        ("CollectMode", Value::from("inactive-or-failed")),
    ];
    let aux: Vec<(&str, Vec<(&str, Value)>)> = Vec::new();
    let res = conn
        .call_method(
            Some("org.freedesktop.systemd1"),
            "/org/freedesktop/systemd1",
            Some("org.freedesktop.systemd1.Manager"),
            "StartTransientUnit",
            &(name, "fail", full_props, &aux),
        )
        .await;
    if res.is_ok() {
        return Ok(());
    }
    // Older systemd versions or restricted user sessions may reject Slice or
    // CollectMode; retry with just PIDs.
    let min_props: Vec<(&str, Value)> = vec![("PIDs", Value::from(pids))];
    conn.call_method(
        Some("org.freedesktop.systemd1"),
        "/org/freedesktop/systemd1",
        Some("org.freedesktop.systemd1.Manager"),
        "StartTransientUnit",
        &(name, "fail", min_props, aux),
    )
    .await
    .map_err(|e| anyhow!("{e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_its_own_scope_under_any_launcher() {
        let gnome = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-gnome-sukurin-4242.scope\n";
        assert_eq!(own_scope(gnome), Some("app-gnome-sukurin-4242.scope"));
        let own = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-sukurin-77.scope\n";
        assert_eq!(own_scope(own), Some("app-sukurin-77.scope"));
        let svc = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-sukurin@autostart.service\n";
        assert_eq!(own_scope(svc), Some("app-sukurin@autostart.service"));
    }

    #[test]
    fn another_apps_scope_or_none_needs_adopting() {
        assert_eq!(own_scope("0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-gnome-albert-9.scope\n"), None);
        assert_eq!(own_scope("0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-gnome-org.gnome.Terminal-9.scope\n"), None);
        assert_eq!(own_scope("0::/init.scope\n"), None);
        assert_eq!(own_scope("0::/user.slice/user-1000.slice/session-2.scope\n"), None);
    }

    #[test]
    fn detects_desktop_name() {
        assert_eq!(desktop_name_from("ubuntu:GNOME"), "GNOME");
        assert_eq!(desktop_name_from("KDE"), "KDE");
        assert_eq!(desktop_name_from("Hyprland"), "Hyprland");
        assert_eq!(desktop_name_from("sway"), "Sway");
        assert_eq!(desktop_name_from(""), "your desktop");
    }
}
