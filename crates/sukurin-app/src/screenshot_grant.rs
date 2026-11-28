//! GNOME shows "Allow Apps to Take Screenshots?" only for the app whose
//! window is focused (gnome-shell's AccessDialog), which a tray click never
//! is. So a focused Sukurin window asks instead, attaching its Wayland/X11
//! parent handle to one silent portal request whose screenshot is thrown away.
//! The permission the portal stores is the point.

use crate::capture::portal;
use crate::identity;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use sukurin_ui::theme::DARK as T;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Grant {
    #[default]
    Unasked,
    Asking,
    Granted,
    Refused,
}

impl Grant {
    /// Checks PermissionStore in the background to see whether screenshot
    /// permission is already granted for Sukurin, without showing any dialog.
    pub fn check<V: 'static>(cx: &mut Context<V>, done: impl Fn(&mut V, Grant, &mut Context<V>) + 'static) {
        cx.spawn(async move |this, cx| {
            let granted = cx.background_executor().spawn(is_granted()).await;
            if granted {
                let _ = this.update(cx, |this, cx| done(this, Grant::Granted, cx));
            }
        })
        .detach();
    }

    /// Sends the request from the focused `window` that owns `cx`; `done` gets the answer.
    pub fn ask<V: 'static>(
        window: &mut Window,
        cx: &mut Context<V>,
        done: impl Fn(&mut V, Grant, &mut Context<V>) + 'static,
    ) {
        window.activate_window();
        let handles = portal::RawHandles::from_window(window);
        cx.spawn(async move |this, cx| {
            let answer = cx
                .background_executor()
                .spawn(async move {
                    if let Err(e) = forget_refusal().await {
                        log::warn!("could not check stored screenshot answer: {e:#}");
                    }
                    let identifier = match handles {
                        Some(h) => h.into_identifier().await,
                        None => None,
                    };
                    let modal = identifier.is_some();
                    match portal::screenshot_for(false, modal, identifier).await {
                        Ok(Some(_)) => Grant::Granted,
                        Ok(None) => Grant::Refused,
                        Err(e) => {
                            log::error!("screenshot permission request failed: {e:#}");
                            Grant::Refused
                        }
                    }
                })
                .await;
            log::info!("screenshot permission: {}", if answer == Grant::Granted { "granted" } else { "refused" });
            let _ = this.update(cx, |this, cx| done(this, answer, cx));
        })
        .detach();
    }
}

/// Reads PermissionStore to check if Sukurin already has `"yes"` stored.
async fn is_granted() -> bool {
    let Ok(apps) = lookup_screenshot_permissions().await else {
        return false;
    };
    let check_ids: Vec<String> = if identity::in_own_scope() {
        vec![identity::APP.to_string()]
    } else {
        identity::portal_app_ids()
    };
    for id in check_ids {
        if let Some(perms) = apps.get(&id) {
            if perms.iter().any(|p| p == "yes") {
                return true;
            }
            if perms.iter().any(|p| p == "no") {
                return false;
            }
        }
    }
    false
}

/// GNOME stores a Deny (or an Esc on its dialog) as a permanent "no", after
/// which silent requests are refused without asking. The user just asked for
/// the dialog, so any stored "no" under Sukurin's effective portal app IDs is
/// cleared first and the desktop asks again.
async fn forget_refusal() -> anyhow::Result<()> {
    use ashpd::zbus;
    let conn = zbus::Connection::session().await?;
    let store = zbus::Proxy::new(
        &conn,
        "org.freedesktop.impl.portal.PermissionStore",
        "/org/freedesktop/impl/portal/PermissionStore",
        "org.freedesktop.impl.portal.PermissionStore",
    )
    .await?;
    let apps = lookup_screenshot_permissions().await.unwrap_or_default();
    for app in identity::portal_app_ids() {
        let stored = apps.get(&app);
        log::info!("stored screenshot answer for {app:?}: {stored:?}");
        if stored.is_some_and(|v| v.iter().any(|p| p == "no")) {
            store.call::<_, _, ()>("DeletePermission", &("screenshot", "screenshot", app.as_str())).await?;
            log::info!("cleared stored refusal for {app:?} so the desktop asks again");
        }
    }
    Ok(())
}

async fn lookup_screenshot_permissions() -> anyhow::Result<std::collections::HashMap<String, Vec<String>>> {
    use ashpd::zbus;
    use std::collections::HashMap;
    let conn = zbus::Connection::session().await?;
    let store = zbus::Proxy::new(
        &conn,
        "org.freedesktop.impl.portal.PermissionStore",
        "/org/freedesktop/impl/portal/PermissionStore",
        "org.freedesktop.impl.portal.PermissionStore",
    )
    .await?;
    let (apps, _): (HashMap<String, Vec<String>>, zbus::zvariant::OwnedValue) =
        store.call("Lookup", &("screenshot", "screenshot")).await?;
    Ok(apps)
}

/// The "Allow screenshots" row for a window that is in front, with what the desktop answered.
pub fn section(grant: Grant, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
    let desktop = identity::desktop_name();
    let label: SharedString = match grant {
        Grant::Unasked | Grant::Refused => "Allow screenshots".into(),
        Grant::Asking => format!("Waiting for {desktop}…").into(),
        Grant::Granted => "Allowed".into(),
    };
    let status: Option<(SharedString, Rgba)> = match grant {
        Grant::Granted => Some((
            "Screenshots allowed. Captures from the tray or a shortcut now open Sukurin's overlay.".into(),
            T.text2,
        )),
        Grant::Refused => Some((
            format!("{desktop} did not allow it. Keep this window in front and try again.").into(),
            T.warn,
        )),
        Grant::Unasked | Grant::Asking => None,
    };
    let description: SharedString = if identity::is_gnome() {
        "GNOME lets Sukurin take screenshots silently once you allow it, and asks only while a Sukurin window is in front. Until then GNOME's own picker takes captures from the tray.".into()
    } else {
        format!(
            "Wayland lets Sukurin take screenshots silently once {desktop} allows it. Click below to test or grant permission."
        )
        .into()
    };
    let idle = matches!(grant, Grant::Unasked | Grant::Refused);
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("Screenshots"))
        .child(div().text_size(px(12.)).text_color(T.text3).child(description))
        .child(
            div()
                .id("allow-screenshots")
                .flex_none()
                .w(px(184.))
                .px(px(10.))
                .h(px(26.))
                .rounded(px(6.))
                .bg(T.control)
                .flex()
                .items_center()
                .text_size(px(12.))
                .text_color(if idle { T.text } else { T.text3 })
                .when(idle, |d| d.hover(|d| d.bg(T.hover)).on_click(on_click))
                .child(label),
        )
        .children(status.map(|(text, color)| div().text_size(px(12.)).text_color(color).child(text)))
}
