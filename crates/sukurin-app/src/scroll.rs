//! Scrolling capture: the HUD shown beside the region while frames are being
//! stitched, and the synthetic wheel input that drives the page on Windows,
//! X11 (XTest), and Wayland (RemoteDesktop portal with manual fallback).

use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use sukurin_ui::icons::{Icon, icon};
use sukurin_ui::theme::{DARK as T, MONO_FONT, UI_FONT};
use sukurin_ui::widgets::kbd;
use std::time::Instant;

pub const WIDTH: f32 = 280.;
pub const HEIGHT: f32 = 236.;
/// Longest stitched result, in logical points.
pub const MAX_POINTS: f32 = 16_000.;
const WARN_AT: f32 = 0.85;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudAction {
    Stop,
    TogglePause,
    Cancel,
}

pub struct ScrollHud {
    scale: f32,
    pub height_px: u32,
    pub frames: u32,
    pub paused: bool,
    pub lost: u32,
    /// Whether synthetic scrolling is active (false = waiting for the user's
    /// own scroll wheel, e.g. when a Wayland compositor declines RemoteDesktop).
    pub auto_scroll: bool,
    /// Optional short status line shown while initializing (e.g. waiting for a
    /// Wayland RemoteDesktop dialog).
    pub status: Option<SharedString>,
    started: Instant,
    focus: FocusHandle,
}

impl EventEmitter<HudAction> for ScrollHud {}

impl ScrollHud {
    pub fn new(scale: f32, auto_scroll: bool, cx: &mut Context<Self>) -> Self {
        Self {
            scale,
            height_px: 0,
            frames: 0,
            paused: false,
            lost: 0,
            auto_scroll,
            status: None,
            started: Instant::now(),
            focus: cx.focus_handle(),
        }
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn max_px(&self) -> u32 {
        (MAX_POINTS * self.scale) as u32
    }

    fn fraction(&self) -> f32 {
        (self.height_px as f32 / self.max_px() as f32).min(1.0)
    }

    fn button(id: &'static str, label: &'static str, key: &'static str, primary: bool) -> Stateful<Div> {
        let (bg, fg) = if primary { (T.text, T.chrome) } else { (T.control, T.text) };
        div()
            .id(id)
            .h(px(30.))
            .px(px(10.))
            .rounded(px(6.))
            .bg(bg)
            .text_color(fg)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .font_weight(FontWeight::MEDIUM)
            .child(label)
            .child(kbd(key).when(primary, |k| k.bg(rgba(0x0000001F)).text_color(fg)))
    }
}

impl Focusable for ScrollHud {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ScrollHud {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.paused {
            window.request_animation_frame();
        }
        let pt = (self.height_px as f32 / self.scale).round() as u32;
        let elapsed = self.started.elapsed().as_secs();
        let near_limit = self.fraction() >= WARN_AT;
        let left_pt = ((self.max_px() - self.height_px.min(self.max_px())) as f32 / self.scale).round();
        let bar = if near_limit { T.warn } else { T.text };
        let hint: SharedString = if let Some(status) = &self.status {
            status.clone()
        } else if self.auto_scroll {
            "Auto-scrolling · your scroll wheel works too".into()
        } else {
            "Scroll the page manually · press ↵ when done".into()
        };
        div()
            .id("scroll-hud")
            .size_full()
            .flex()
            .flex_col()
            .bg(T.chrome)
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(0xFFFFFF14))
            .overflow_hidden()
            .font_family(UI_FONT)
            .text_size(px(13.))
            .text_color(T.text)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, ev: &KeyDownEvent, _, cx| match ev.keystroke.key.as_str() {
                "enter" => cx.emit(HudAction::Stop),
                "space" => cx.emit(HudAction::TogglePause),
                "escape" => cx.emit(HudAction::Cancel),
                _ => {}
            }))
            .child(
                div()
                    .h(px(40.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(14.))
                    .border_b_1()
                    .border_color(T.line)
                    .child(div().size(px(8.)).rounded(px(4.)).when(self.paused, |d| d.border_1().border_color(T.text3)).when(!self.paused, |d| d.bg(T.text)))
                    .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(if self.paused { "Scrolling capture · paused" } else { "Scrolling capture" }))
                    .child(div().font_family(MONO_FONT).text_size(px(12.)).text_color(T.text3).child(format!("{:02}:{:02}", elapsed / 60, elapsed % 60))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .p(px(14.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_size(px(11.)).text_color(T.text3).font_weight(FontWeight::MEDIUM).child("HEIGHT"))
                            .child(div().font_family(MONO_FONT).text_size(px(22.)).line_height(px(28.)).child(format!("{pt} pt")))
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_size(px(11.))
                                    .text_color(T.text3)
                                    .child(format!("{} px · {} frames{}", self.height_px, self.frames, if self.lost > 0 { format!(" · {} skipped", self.lost) } else { String::new() })),
                            ),
                    )
                    .child(
                        div()
                            .h(px(4.))
                            .rounded(px(2.))
                            .bg(T.hover)
                            .overflow_hidden()
                            .child(div().h_full().w(relative(self.fraction())).bg(bar)),
                    )
                    .when(near_limit, |d| {
                        d.child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .items_center()
                                .text_size(px(12.))
                                .text_color(T.warn)
                                .child(icon(Icon::Timer).size(px(14.)).text_color(T.warn))
                                .child(format!("{left_pt} pt left before the {} pt limit", MAX_POINTS as u32)),
                        )
                    })
                    .when(!near_limit, |d| {
                        d.child(div().text_size(px(12.)).text_color(T.text3).child(hint))
                    }),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .p(px(12.))
                    .border_t_1()
                    .border_color(T.line)
                    .child(Self::button("stop", "Stop", "↵", true).flex_1().on_click(cx.listener(|_, _, _, cx| cx.emit(HudAction::Stop))))
                    .child(
                        Self::button("pause", if self.paused { "Resume" } else { "Pause" }, "space", false)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(HudAction::TogglePause))),
                    )
                    .child(Self::button("cancel", "Cancel", "esc", false).on_click(cx.listener(|_, _, _, cx| cx.emit(HudAction::Cancel)))),
            )
    }
}

/// Platform synthetic scroll session. Owns any X11 connection or Wayland
/// RemoteDesktop portal session for the duration of one scrolling capture.
pub struct Driver {
    #[cfg(target_os = "linux")]
    backend: LinuxBackend,
}

#[cfg(target_os = "linux")]
enum LinuxBackend {
    X11 {
        conn: xcb::Connection,
    },
    Wayland {
        proxy: ashpd::desktop::remote_desktop::RemoteDesktop,
        session: ashpd::desktop::Session<ashpd::desktop::remote_desktop::RemoteDesktop>,
    },
    Manual,
}

/// Target cursor placement when a scrolling session starts.
#[derive(Clone, Copy)]
pub struct Target {
    /// Center of the selected scrolling region, in virtual-desktop physical pixels.
    #[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
    pub center_x: i32,
    #[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
    pub center_y: i32,
    /// Relative logical offset from where the mouse was released in the overlay
    /// to the center of the scrolling region (used on Wayland where absolute
    /// cursor positioning without a screencast stream is unavailable).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub delta_logical_x: f64,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub delta_logical_y: f64,
}

impl Driver {
    /// Opens a scroll driver and moves the pointer into `target`.
    /// On Linux Wayland this requests a persisted `RemoteDesktop` pointer
    /// session (attaching the dialog to `handles` on the first run) and falls
    /// back cleanly to manual scrolling if the compositor declines or lacks it.
    pub async fn start(
        target: Target,
        #[cfg(target_os = "linux")] handles: Option<crate::capture::portal::RawHandles>,
    ) -> Self {
        #[cfg(windows)]
        {
            move_cursor_win(target.center_x, target.center_y);
            Self {}
        }
        #[cfg(target_os = "linux")]
        {
            if crate::capture::wayland() {
                match start_wayland_driver(target, handles).await {
                    Ok(backend) => Self { backend },
                    Err(e) => {
                        log::warn!("Wayland auto-scroll unavailable ({e:#}); falling back to manual scrolling");
                        Self { backend: LinuxBackend::Manual }
                    }
                }
            } else {
                match start_x11_driver(target) {
                    Ok(backend) => Self { backend },
                    Err(e) => {
                        log::warn!("X11 XTest auto-scroll unavailable ({e:#}); falling back to manual scrolling");
                        Self { backend: LinuxBackend::Manual }
                    }
                }
            }
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = target;
            Self {}
        }
    }

    pub fn can_auto_scroll(&self) -> bool {
        #[cfg(windows)]
        {
            true
        }
        #[cfg(target_os = "linux")]
        {
            !matches!(self.backend, LinuxBackend::Manual)
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            false
        }
    }

    /// Scrolls whatever is under the cursor down by `notches` wheel notches.
    pub async fn wheel_down(&self, notches: i32) {
        if notches <= 0 {
            return;
        }
        #[cfg(windows)]
        unsafe {
            use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput};
            let input = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: (-120 * notches) as u32, dwFlags: MOUSEEVENTF_WHEEL, time: 0, dwExtraInfo: 0 },
                },
            };
            SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
        }
        #[cfg(target_os = "linux")]
        match &self.backend {
            LinuxBackend::X11 { conn } => {
                use xcb::Xid as _;
                // X11 core protocol: ButtonPress = 4, ButtonRelease = 5; button 5 = wheel down.
                const BUTTON_PRESS: u8 = 4;
                const BUTTON_RELEASE: u8 = 5;
                const WHEEL_DOWN: u8 = 5;
                for _ in 0..notches {
                    conn.send_request(&xcb::xtest::FakeInput {
                        r#type: BUTTON_PRESS,
                        detail: WHEEL_DOWN,
                        time: 0,
                        root: xcb::x::Window::none(),
                        root_x: 0,
                        root_y: 0,
                        deviceid: 0,
                    });
                    conn.send_request(&xcb::xtest::FakeInput {
                        r#type: BUTTON_RELEASE,
                        detail: WHEEL_DOWN,
                        time: 0,
                        root: xcb::x::Window::none(),
                        root_x: 0,
                        root_y: 0,
                        deviceid: 0,
                    });
                }
                if let Err(e) = conn.flush() {
                    log::warn!("XTest scroll flush failed: {e}");
                }
            }
            LinuxBackend::Wayland { proxy, session } => {
                use ashpd::desktop::remote_desktop::Axis;
                // In Wayland / xdg-desktop-portal, positive vertical steps scroll down.
                if let Err(e) = proxy.notify_pointer_axis_discrete(session, Axis::Vertical, notches, Default::default()).await {
                    log::warn!("Wayland RemoteDesktop scroll failed: {e}");
                }
            }
            LinuxBackend::Manual => {}
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = notches;
    }

    /// Cleanly tears down any active desktop session (such as RemoteDesktop on Wayland).
    pub async fn close(self) {
        #[cfg(target_os = "linux")]
        if let LinuxBackend::Wayland { session, .. } = self.backend
            && let Err(e) = session.close().await
        {
            log::debug!("closing RemoteDesktop session: {e}");
        }
    }
}

#[cfg(windows)]
fn move_cursor_win(x: i32, y: i32) {
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SetCursorPos(x, y);
    }
}

#[cfg(target_os = "linux")]
fn start_x11_driver(target: Target) -> anyhow::Result<LinuxBackend> {
    use anyhow::{Context as _, anyhow};
    use xcb::Xid as _;
    let (conn, screen) = xcb::Connection::connect_with_extensions(None, &[xcb::Extension::Test], &[])
        .context("connecting to X11 with XTEST")?;
    let _ = conn
        .wait_for_reply(conn.send_request(&xcb::xtest::GetVersion { major_version: 2, minor_version: 2 }))
        .context("XTEST extension unavailable")?;
    let root = conn.get_setup().roots().nth(screen as usize).ok_or_else(|| anyhow!("no X screen"))?.root();
    conn.send_request(&xcb::x::WarpPointer {
        src_window: xcb::x::Window::none(),
        dst_window: root,
        src_x: 0,
        src_y: 0,
        src_width: 0,
        src_height: 0,
        dst_x: target.center_x.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
        dst_y: target.center_y.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
    });
    conn.flush().context("flushing WarpPointer")?;
    log::info!("X11 XTest auto-scroll active");
    Ok(LinuxBackend::X11 { conn })
}

#[cfg(target_os = "linux")]
async fn start_wayland_driver(
    target: Target,
    handles: Option<crate::capture::portal::RawHandles>,
) -> anyhow::Result<LinuxBackend> {
    use anyhow::{Context as _, anyhow};
    use ashpd::desktop::PersistMode;
    use ashpd::desktop::remote_desktop::{DeviceType, RemoteDesktop, SelectDevicesOptions};
    use ashpd::enumflags2::BitFlags;

    let proxy = RemoteDesktop::new().await.context("org.freedesktop.portal.RemoteDesktop")?;
    let session = proxy.create_session(Default::default()).await.context("create RemoteDesktop session")?;
    let saved_token = crate::settings::Settings::load().remote_desktop_token;
    let mut opts = SelectDevicesOptions::default()
        .set_devices(BitFlags::from(DeviceType::Pointer))
        .set_persist_mode(PersistMode::ExplicitlyRevoked);
    if let Some(token) = saved_token.as_deref() {
        opts = opts.set_restore_token(token);
    }
    proxy
        .select_devices(&session, opts)
        .await
        .context("select RemoteDesktop pointer")?
        .response()
        .context("RemoteDesktop SelectDevices rejected")?;
    let identifier = match handles {
        Some(h) => h.into_identifier().await,
        None => None,
    };
    let started = std::time::Instant::now();
    let selected = proxy
        .start(&session, identifier.as_ref(), Default::default())
        .await
        .context("start RemoteDesktop session")?
        .response()
        .context("RemoteDesktop permission declined")?;
    let dialog_shown = started.elapsed() > std::time::Duration::from_millis(450);
    if let Some(new_token) = selected.restore_token() {
        let mut settings = crate::settings::Settings::load();
        if settings.remote_desktop_token.as_deref() != Some(new_token) {
            settings.remote_desktop_token = Some(new_token.to_string());
            if let Err(e) = settings.save() {
                log::warn!("could not save RemoteDesktop restore token: {e:#}");
            }
        }
    }
    if !selected.devices().contains(DeviceType::Pointer) {
        let _ = session.close().await;
        return Err(anyhow!("RemoteDesktop session granted no pointer device"));
    }
    // Only nudge from the drag-release point to the region center if no
    // permission dialog interrupted the pointer position in between.
    if !dialog_shown && (target.delta_logical_x.abs() > 1.0 || target.delta_logical_y.abs() > 1.0) {
        if let Err(e) = proxy
            .notify_pointer_motion(&session, target.delta_logical_x, target.delta_logical_y, Default::default())
            .await
        {
            log::debug!("could not nudge pointer to region center: {e}");
        }
    }
    log::info!("Wayland RemoteDesktop auto-scroll active");
    Ok(LinuxBackend::Wayland { proxy, session })
}
