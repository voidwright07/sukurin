//! Scrolling capture: the HUD shown beside the region while frames are being
//! stitched, and the synthetic wheel input (plus optional flash-free PipeWire
//! frame stream on Wayland) that drives the page on Windows, X11, and Wayland.

use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use sukurin_core::RectPx;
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
    /// Wayland portal dialog).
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

/// Platform synthetic scroll session. Owns any X11 connection, Wayland
/// RemoteDesktop portal session, or flash-free PipeWire ScreenCast stream for
/// the duration of one scrolling capture.
pub struct Driver {
    #[cfg(target_os = "linux")]
    backend: LinuxBackend,
}

#[cfg(target_os = "linux")]
enum LinuxBackend {
    X11 {
        conn: xcb::Connection,
    },
    /// Combined RemoteDesktop + ScreenCast PipeWire session: flash-free,
    /// microsecond shared-memory frames, hidden cursor, and exact pointer
    /// placement.
    WaylandPipeWire {
        proxy: ashpd::desktop::remote_desktop::RemoteDesktop,
        session: ashpd::desktop::Session<ashpd::desktop::remote_desktop::RemoteDesktop>,
        stream: crate::capture::pipewire_stream::PipeWireStream,
        can_scroll: bool,
        display_size: (u32, u32),
        region_in_display: RectPx,
        rel_rect: (f64, f64, f64, f64),
    },
    /// Pointer-only RemoteDesktop fallback when ScreenCast/PipeWire is unavailable.
    WaylandPortal {
        proxy: ashpd::desktop::remote_desktop::RemoteDesktop,
        session: ashpd::desktop::Session<ashpd::desktop::remote_desktop::RemoteDesktop>,
    },
    Manual,
}

/// Target cursor and region geometry when a scrolling session starts.
#[derive(Clone, Copy)]
pub struct Target {
    /// Center of the selected scrolling region, in virtual-desktop physical pixels.
    #[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
    pub center_x: i32,
    #[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
    pub center_y: i32,
    /// Relative logical offset from where the mouse was released in the overlay
    /// to the center of the scrolling region (pointer-only Wayland fallback).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub delta_logical_x: f64,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub delta_logical_y: f64,
    /// Display size in the overlay frame's pixels.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub display_size: (u32, u32),
    /// Logical display size (points).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub logical_display_size: (f64, f64),
    /// Region rectangle relative to `display`'s origin, in overlay frame pixels.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub region_in_display: RectPx,
    /// Normalized `(x, y, w, h)` of the scrolling region within `display` (`[0, 1]`).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub rel_rect: (f64, f64, f64, f64),
}

impl Driver {
    /// Opens a scroll driver and moves the pointer into `target`.
    /// On Linux Wayland this prefers a combined `RemoteDesktop` + `ScreenCast`
    /// PipeWire session (flash-free, hidden cursor, exact pointer warp), falls
    /// back to pointer-only `RemoteDesktop` if PipeWire/ScreenCast is
    /// unavailable, and finally falls back cleanly to manual scrolling.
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
                match start_wayland_pipewire(target, handles).await {
                    Ok(backend) => Self { backend },
                    Err(WaylandStartErr::Cancelled) => {
                        log::info!("Wayland RemoteDesktop+ScreenCast prompt cancelled; using manual scrolling");
                        Self { backend: LinuxBackend::Manual }
                    }
                    Err(WaylandStartErr::Unavailable(e)) => {
                        log::warn!("Wayland PipeWire scrolling unavailable ({e:#}); trying pointer-only RemoteDesktop");
                        match start_wayland_pointer_only(target, handles).await {
                            Ok(backend) => Self { backend },
                            Err(e2) => {
                                log::warn!("Wayland auto-scroll unavailable ({e2:#}); falling back to manual scrolling");
                                Self { backend: LinuxBackend::Manual }
                            }
                        }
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
            match &self.backend {
                LinuxBackend::X11 { .. } | LinuxBackend::WaylandPortal { .. } => true,
                LinuxBackend::WaylandPipeWire { can_scroll, .. } => *can_scroll,
                LinuxBackend::Manual => false,
            }
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            false
        }
    }

    /// Whether this driver supplies live flash-free frames directly from PipeWire.
    #[cfg(target_os = "linux")]
    pub fn has_pipewire_frames(&self) -> bool {
        matches!(self.backend, LinuxBackend::WaylandPipeWire { .. })
    }

    #[cfg(target_os = "linux")]
    pub fn pipewire_seq(&self) -> u64 {
        match &self.backend {
            LinuxBackend::WaylandPipeWire { stream, .. } => stream.seq(),
            _ => 0,
        }
    }

    /// Reads the latest (or next after `after_seq`) frame from the active
    /// PipeWire stream and crops it to the selected scrolling region.
    #[cfg(target_os = "linux")]
    pub fn grab_pipewire_region(
        &self,
        after_seq: Option<u64>,
        timeout: std::time::Duration,
    ) -> anyhow::Result<sukurin_core::Bitmap> {
        use anyhow::{Context as _, anyhow};
        let LinuxBackend::WaylandPipeWire { stream, display_size, region_in_display, rel_rect, .. } = &self.backend else {
            return Err(anyhow!("PipeWire stream is not active"));
        };
        let frame = match after_seq {
            Some(seq) => stream.wait_frame_after(seq, timeout)?,
            None => stream.latest()?,
        };
        let crop = map_region_to_frame(frame.bounds(), *display_size, *region_in_display, *rel_rect);
        frame.crop(crop).context("scroll region outside PipeWire frame")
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
            LinuxBackend::WaylandPipeWire { proxy, session, can_scroll: true, .. }
            | LinuxBackend::WaylandPortal { proxy, session } => {
                use ashpd::desktop::remote_desktop::Axis;
                // In Wayland / xdg-desktop-portal, positive vertical steps scroll down.
                if let Err(e) = proxy.notify_pointer_axis_discrete(session, Axis::Vertical, notches, Default::default()).await {
                    log::warn!("Wayland RemoteDesktop scroll failed: {e}");
                }
            }
            LinuxBackend::WaylandPipeWire { can_scroll: false, .. } | LinuxBackend::Manual => {}
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = notches;
    }

    /// Cleanly tears down any active PipeWire thread and portal session.
    pub async fn close(self) {
        #[cfg(target_os = "linux")]
        match self.backend {
            LinuxBackend::WaylandPipeWire { session, stream, .. } => {
                stream.close();
                if let Err(e) = session.close().await {
                    log::debug!("closing combined RemoteDesktop+ScreenCast session: {e}");
                }
            }
            LinuxBackend::WaylandPortal { session, .. } => {
                if let Err(e) = session.close().await {
                    log::debug!("closing RemoteDesktop session: {e}");
                }
            }
            LinuxBackend::X11 { .. } | LinuxBackend::Manual => {}
        }
    }
}

/// Maps the selected scrolling region from the overlay's display pixel space
/// into a PipeWire stream frame of size `frame_bounds`. Keeps exact pixels when
/// dimensions match, and scales proportionally when GNOME's screenshot stage
/// scale differs from the monitor's native PipeWire stream size.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn map_region_to_frame(
    frame_bounds: RectPx,
    display_size: (u32, u32),
    region_in_display: RectPx,
    rel_rect: (f64, f64, f64, f64),
) -> RectPx {
    if (frame_bounds.w, frame_bounds.h) == display_size
        && let Some(exact) = region_in_display.intersect(&frame_bounds)
    {
        return exact;
    }
    let fw = frame_bounds.w as f64;
    let fh = frame_bounds.h as f64;
    let x = (rel_rect.0 * fw).round().clamp(0.0, (frame_bounds.w.saturating_sub(1)) as f64) as i32;
    let y = (rel_rect.1 * fh).round().clamp(0.0, (frame_bounds.h.saturating_sub(1)) as f64) as i32;
    let max_w = frame_bounds.w.saturating_sub(x as u32).max(1);
    let max_h = frame_bounds.h.saturating_sub(y as u32).max(1);
    let w = ((rel_rect.2 * fw).round() as u32).clamp(1, max_w);
    let h = ((rel_rect.3 * fh).round() as u32).clamp(1, max_h);
    RectPx::new(x, y, w, h)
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
enum WaylandStartErr {
    Cancelled,
    Unavailable(anyhow::Error),
}

#[cfg(target_os = "linux")]
fn pick_stream<'a>(
    streams: &'a [ashpd::desktop::screencast::Stream],
    logical_display_size: (f64, f64),
) -> Option<&'a ashpd::desktop::screencast::Stream> {
    if streams.len() <= 1 {
        return streams.first();
    }
    streams
        .iter()
        .min_by(|a, b| {
            let err = |s: &ashpd::desktop::screencast::Stream| match s.size() {
                Some((w, h)) => (w as f64 - logical_display_size.0).abs() + (h as f64 - logical_display_size.1).abs(),
                None => f64::INFINITY,
            };
            err(a).total_cmp(&err(b))
        })
        .or_else(|| streams.first())
}

#[cfg(target_os = "linux")]
async fn start_wayland_pipewire(
    target: Target,
    handles: Option<crate::capture::portal::RawHandles>,
) -> Result<LinuxBackend, WaylandStartErr> {
    use anyhow::{Context as _, anyhow};
    use ashpd::desktop::PersistMode;
    use ashpd::desktop::remote_desktop::{DeviceType, RemoteDesktop, SelectDevicesOptions};
    use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
    use ashpd::enumflags2::BitFlags;

    let remote = RemoteDesktop::new()
        .await
        .context("org.freedesktop.portal.RemoteDesktop")
        .map_err(WaylandStartErr::Unavailable)?;
    let screencast = Screencast::new()
        .await
        .context("org.freedesktop.portal.ScreenCast")
        .map_err(WaylandStartErr::Unavailable)?;
    let session = remote
        .create_session(Default::default())
        .await
        .context("create combined RemoteDesktop+ScreenCast session")
        .map_err(WaylandStartErr::Unavailable)?;

    let saved_token = crate::settings::Settings::load().screencast_scroll_token;
    let mut dev_opts = SelectDevicesOptions::default()
        .set_devices(BitFlags::from(DeviceType::Pointer))
        .set_persist_mode(PersistMode::ExplicitlyRevoked);
    if let Some(token) = saved_token.as_deref() {
        dev_opts = dev_opts.set_restore_token(token);
    }
    remote
        .select_devices(&session, dev_opts)
        .await
        .context("select RemoteDesktop pointer")
        .and_then(|r| r.response().context("RemoteDesktop SelectDevices rejected"))
        .map_err(WaylandStartErr::Unavailable)?;

    let mut src_opts = SelectSourcesOptions::default()
        .set_sources(BitFlags::from(SourceType::Monitor))
        .set_multiple(false)
        .set_cursor_mode(CursorMode::Hidden)
        .set_persist_mode(PersistMode::ExplicitlyRevoked);
    if let Some(token) = saved_token.as_deref() {
        src_opts = src_opts.set_restore_token(token);
    }
    if let Err(e) = screencast
        .select_sources(&session, src_opts)
        .await
        .context("select ScreenCast monitor")
        .and_then(|r| r.response().context("ScreenCast SelectSources rejected"))
    {
        let _ = session.close().await;
        return Err(WaylandStartErr::Unavailable(e));
    }

    let identifier = handles.and_then(crate::capture::portal::RawHandles::into_identifier);
    let req = match remote.start(&session, identifier.as_ref(), Default::default()).await {
        Ok(r) => r,
        Err(e) => {
            let _ = session.close().await;
            return Err(WaylandStartErr::Unavailable(anyhow!("start combined session: {e}")));
        }
    };
    let selected = match req.response() {
        Ok(s) => s,
        Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => {
            let _ = session.close().await;
            return Err(WaylandStartErr::Cancelled);
        }
        Err(e) => {
            let _ = session.close().await;
            return Err(WaylandStartErr::Unavailable(anyhow!("combined session response: {e}")));
        }
    };

    if let Some(new_token) = selected.restore_token() {
        let mut settings = crate::settings::Settings::load();
        if settings.screencast_scroll_token.as_deref() != Some(new_token) {
            settings.screencast_scroll_token = Some(new_token.to_string());
            if let Err(e) = settings.save() {
                log::warn!("could not save ScreenCast+RemoteDesktop restore token: {e:#}");
            }
        }
    }

    let Some(pw_info) = pick_stream(selected.streams(), target.logical_display_size) else {
        let _ = session.close().await;
        return Err(WaylandStartErr::Unavailable(anyhow!("ScreenCast returned no monitor stream")));
    };
    let node_id = pw_info.pipe_wire_node_id();
    let stream_logical = pw_info
        .size()
        .map(|(w, h)| (w.max(1) as f64, h.max(1) as f64))
        .unwrap_or(target.logical_display_size);

    let fd = match screencast.open_pipe_wire_remote(&session, Default::default()).await {
        Ok(fd) => fd,
        Err(e) => {
            let _ = session.close().await;
            return Err(WaylandStartErr::Unavailable(anyhow!("open PipeWire remote: {e}")));
        }
    };

    let stream = match crate::capture::pipewire_stream::PipeWireStream::connect(
        fd,
        node_id,
        std::time::Duration::from_secs(3),
    ) {
        Ok(s) => s,
        Err(e) => {
            let _ = session.close().await;
            return Err(WaylandStartErr::Unavailable(e));
        }
    };

    let can_scroll = selected.devices().contains(DeviceType::Pointer);
    if can_scroll {
        let abs_x = (target.rel_rect.0 + target.rel_rect.2 * 0.5) * stream_logical.0;
        let abs_y = (target.rel_rect.1 + target.rel_rect.3 * 0.5) * stream_logical.1;
        if let Err(e) = remote
            .notify_pointer_motion_absolute(&session, node_id, abs_x, abs_y, Default::default())
            .await
        {
            log::debug!("notify_pointer_motion_absolute failed ({e}); keeping pointer as-is");
        }
    }

    log::info!(
        "Wayland flash-free PipeWire scrolling active (node {node_id}, auto_scroll {can_scroll})"
    );
    Ok(LinuxBackend::WaylandPipeWire {
        proxy: remote,
        session,
        stream,
        can_scroll,
        display_size: target.display_size,
        region_in_display: target.region_in_display,
        rel_rect: target.rel_rect,
    })
}

#[cfg(target_os = "linux")]
async fn start_wayland_pointer_only(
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
    let identifier = handles.and_then(crate::capture::portal::RawHandles::into_identifier);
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
    log::info!("Wayland RemoteDesktop auto-scroll active (portal screenshot fallback)");
    Ok(LinuxBackend::WaylandPortal { proxy, session })
}

#[cfg(test)]
mod tests {
    use super::{RectPx, map_region_to_frame};

    #[test]
    fn map_region_keeps_exact_rect_when_stream_matches_display() {
        let r = RectPx::new(100, 200, 600, 800);
        let rel = (100. / 2560., 200. / 1440., 600. / 2560., 800. / 1440.);
        let mapped = map_region_to_frame(RectPx::new(0, 0, 2560, 1440), (2560, 1440), r, rel);
        assert_eq!(mapped, r);
    }

    #[test]
    fn map_region_scales_proportionally_when_pipewire_differs_from_stage_scale() {
        // E.g. 1920x1080 monitor upscaled to 3840x2160 in GNOME's portal screenshot,
        // while PipeWire streams native 1920x1080 pixels.
        let r = RectPx::new(200, 400, 1000, 1200);
        let rel = (200. / 3840., 400. / 2160., 1000. / 3840., 1200. / 2160.);
        let mapped = map_region_to_frame(RectPx::new(0, 0, 1920, 1080), (3840, 2160), r, rel);
        assert_eq!(mapped, RectPx::new(100, 200, 500, 600));
    }
}
