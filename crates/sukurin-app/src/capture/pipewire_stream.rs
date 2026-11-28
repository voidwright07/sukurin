//! Flash-free Wayland frame capture over a PipeWire ScreenCast node.
//!
//! Connects to the portal-provided PipeWire remote fd on a dedicated thread,
//! negotiates raw BGRA/BGRx/RGBA/RGBx shared-memory buffers, and keeps the
//! latest frame ready in memory for microsecond reads without GNOME's
//! screenshot flash or PNG disk round-trips.

use anyhow::{Context as _, Result, anyhow};
use pipewire::{
    channel,
    context::ContextRc,
    keys::{MEDIA_CATEGORY, MEDIA_ROLE, MEDIA_TYPE},
    main_loop::MainLoopRc,
    properties,
    spa::{
        param::{
            ParamType,
            format::{FormatProperties, MediaSubtype, MediaType},
            format_utils,
            video::{VideoFormat, VideoInfoRaw},
        },
        pod::{self, Pod, serialize::PodSerializer},
        utils::{Direction, Fraction, Rectangle, SpaTypes},
    },
    stream::{StreamFlags, StreamRc, StreamState},
};
use std::io::Cursor;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Condvar, Mutex, Once};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use sukurin_core::Bitmap;

static PW_INIT: Once = Once::new();

struct FrameSlot {
    seq: u64,
    frame: Option<Bitmap>,
    error: Option<String>,
    closed: bool,
}

/// A live PipeWire screen-cast consumer backed by a single PipeWire loop thread.
pub struct PipeWireStream {
    shared: Arc<(Mutex<FrameSlot>, Condvar)>,
    stop_tx: Option<channel::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl PipeWireStream {
    /// Connects to `node_id` through the portal's PipeWire remote `fd` and
    /// waits up to `timeout` for the first decoded frame.
    pub fn connect(fd: OwnedFd, node_id: u32, timeout: Duration) -> Result<Self> {
        PW_INIT.call_once(pipewire::init);
        let shared = Arc::new((
            Mutex::new(FrameSlot { seq: 0, frame: None, error: None, closed: false }),
            Condvar::new(),
        ));
        let (stop_tx, stop_rx) = channel::channel::<()>();
        let worker_shared = shared.clone();
        let thread = thread::Builder::new()
            .name("pipewire-scroll".into())
            .spawn(move || {
                if let Err(e) = run_loop(fd, node_id, stop_rx, &worker_shared) {
                    log::warn!("PipeWire stream thread ended with error: {e:#}");
                    let (lock, cv) = &*worker_shared;
                    if let Ok(mut slot) = lock.lock() {
                        if slot.error.is_none() {
                            slot.error = Some(format!("{e:#}"));
                        }
                        slot.closed = true;
                        cv.notify_all();
                    }
                } else {
                    let (lock, cv) = &*worker_shared;
                    if let Ok(mut slot) = lock.lock() {
                        slot.closed = true;
                        cv.notify_all();
                    }
                }
            })
            .context("spawning PipeWire stream thread")?;

        let stream = Self { shared, stop_tx: Some(stop_tx), thread: Some(thread) };
        stream.wait_first_frame(timeout)?;
        Ok(stream)
    }

    fn wait_first_frame(&self, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        let (lock, cv) = &*self.shared;
        let mut slot = lock.lock().map_err(|_| anyhow!("PipeWire frame lock poisoned"))?;
        while slot.frame.is_none() && !slot.closed {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Err(anyhow!("timed out waiting for first PipeWire frame"));
            };
            let (guard, result) = cv.wait_timeout(slot, remaining).map_err(|_| anyhow!("PipeWire wait poisoned"))?;
            slot = guard;
            if result.timed_out() && slot.frame.is_none() {
                return Err(anyhow!("timed out waiting for first PipeWire frame"));
            }
        }
        if slot.frame.is_some() {
            Ok(())
        } else if let Some(err) = &slot.error {
            Err(anyhow!("PipeWire stream failed: {err}"))
        } else {
            Err(anyhow!("PipeWire stream closed before delivering a frame"))
        }
    }

    /// Returns a clone of the most recently received frame, if any.
    pub fn latest(&self) -> Result<Bitmap> {
        let (lock, _) = &*self.shared;
        let slot = lock.lock().map_err(|_| anyhow!("PipeWire frame lock poisoned"))?;
        if let Some(frame) = &slot.frame {
            return Ok(frame.clone());
        }
        if let Some(err) = &slot.error {
            return Err(anyhow!("PipeWire stream failed: {err}"));
        }
        Err(anyhow!("no PipeWire frame available"))
    }

    /// Sequence number of the latest delivered frame.
    pub fn seq(&self) -> u64 {
        self.shared.0.lock().map(|s| s.seq).unwrap_or(0)
    }

    /// Waits up to `timeout` for a frame newer than `after_seq`, then returns the
    /// latest frame (even if the screen didn't repaint, e.g. at the bottom of a page).
    pub fn wait_frame_after(&self, after_seq: u64, timeout: Duration) -> Result<Bitmap> {
        let deadline = Instant::now() + timeout;
        let (lock, cv) = &*self.shared;
        let mut slot = lock.lock().map_err(|_| anyhow!("PipeWire frame lock poisoned"))?;
        while slot.seq <= after_seq && !slot.closed {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let (guard, result) = cv.wait_timeout(slot, remaining).map_err(|_| anyhow!("PipeWire wait poisoned"))?;
            slot = guard;
            if result.timed_out() {
                break;
            }
        }
        if let Some(frame) = &slot.frame {
            Ok(frame.clone())
        } else if let Some(err) = &slot.error {
            Err(anyhow!("PipeWire stream failed: {err}"))
        } else {
            Err(anyhow!("PipeWire stream closed without a frame"))
        }
    }

    pub fn close(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PipeWireStream {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct ListenerData {
    format: VideoInfoRaw,
    has_format: bool,
}

fn run_loop(
    fd: OwnedFd,
    node_id: u32,
    stop_rx: channel::Receiver<()>,
    shared: &Arc<(Mutex<FrameSlot>, Condvar)>,
) -> Result<()> {
    let main_loop = MainLoopRc::new(None).map_err(|e| anyhow!("PipeWire MainLoop: {e}"))?;
    let context = ContextRc::new(&main_loop, None).map_err(|e| anyhow!("PipeWire Context: {e}"))?;
    let core = context.connect_fd_rc(fd, None).map_err(|e| anyhow!("PipeWire connect_fd: {e}"))?;

    let stream = StreamRc::new(
        core,
        "sukurin-scroll",
        properties::properties! {
            *MEDIA_TYPE => "Video",
            *MEDIA_CATEGORY => "Capture",
            *MEDIA_ROLE => "Screen",
        },
    )
    .map_err(|e| anyhow!("PipeWire Stream: {e}"))?;

    let state_loop = main_loop.clone();
    let state_shared = shared.clone();
    let frame_shared = shared.clone();

    let _listener = stream
        .add_local_listener_with_user_data(ListenerData { format: VideoInfoRaw::default(), has_format: false })
        .state_changed(move |_, _, old, new| {
            log::debug!("PipeWire stream state: {old:?} -> {new:?}");
            if let StreamState::Error(msg) = new {
                let (lock, cv) = &*state_shared;
                if let Ok(mut slot) = lock.lock() {
                    slot.error = Some(msg.to_string());
                    slot.closed = true;
                    cv.notify_all();
                }
                state_loop.quit();
            }
        })
        .param_changed(|_, user_data, id, param| {
            let Some(param) = param else { return };
            if id != ParamType::Format.as_raw() {
                return;
            }
            let Ok((media_type, media_subtype)) = format_utils::parse_format(param) else {
                return;
            };
            if media_type != MediaType::Video || media_subtype != MediaSubtype::Raw {
                return;
            }
            if let Err(e) = user_data.format.parse(param) {
                log::warn!("PipeWire VideoInfoRaw parse failed: {e}");
                return;
            }
            user_data.has_format = true;
            log::info!(
                "PipeWire format negotiated: {:?} {}x{}",
                user_data.format.format(),
                user_data.format.size().width,
                user_data.format.size().height
            );
        })
        .process(move |stream, user_data| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            if !user_data.has_format {
                return;
            }
            let size = user_data.format.size();
            let (w, h) = (size.width, size.height);
            if w == 0 || h == 0 {
                return;
            }
            let fmt = user_data.format.format();
            let datas = buffer.datas_mut();
            if datas.is_empty() {
                return;
            }
            let chunk = datas[0].chunk();
            let offset = chunk.offset() as usize;
            let chunk_size = chunk.size() as usize;
            let stride = chunk.stride();
            if chunk_size == 0 {
                return;
            }
            let Some(raw) = datas[0].data() else {
                return;
            };
            let end = offset.saturating_add(chunk_size).min(raw.len());
            if offset >= end {
                return;
            }
            if let Some(bitmap) = decode_bgra(&raw[offset..end], w, h, stride, fmt) {
                let (lock, cv) = &*frame_shared;
                if let Ok(mut slot) = lock.lock() {
                    slot.seq = slot.seq.wrapping_add(1);
                    slot.frame = Some(bitmap);
                    cv.notify_all();
                }
            }
        })
        .register()
        .map_err(|e| anyhow!("PipeWire listener register: {e}"))?;

    let obj = pod::object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        pod::property!(FormatProperties::MediaType, Id, MediaType::Video),
        pod::property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        pod::property!(
            FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::BGRx,
            VideoFormat::BGRx,
            VideoFormat::BGRA,
            VideoFormat::RGBx,
            VideoFormat::RGBA,
            VideoFormat::RGB,
        ),
        pod::property!(
            FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            Rectangle { width: 1920, height: 1080 },
            Rectangle { width: 1, height: 1 },
            Rectangle { width: 16384, height: 16384 }
        ),
        pod::property!(
            FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            Fraction { num: 30, denom: 1 },
            Fraction { num: 0, denom: 1 },
            Fraction { num: 120, denom: 1 }
        ),
    );
    let values = PodSerializer::serialize(Cursor::new(Vec::new()), &pod::Value::Object(obj))
        .map_err(|e| anyhow!("serializing PipeWire format pod: {e:?}"))?
        .0
        .into_inner();
    let mut params = [Pod::from_bytes(&values).ok_or_else(|| anyhow!("invalid PipeWire format pod"))?];

    stream
        .connect(Direction::Input, Some(node_id), StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS, &mut params)
        .map_err(|e| anyhow!("PipeWire stream connect: {e}"))?;

    let quit_loop = main_loop.clone();
    let _stop = stop_rx.attach(main_loop.loop_(), move |_| {
        quit_loop.quit();
    });

    main_loop.run();
    Ok(())
}

/// Converts a PipeWire raw video buffer (respecting row `stride`) into
/// Sukurin's native BGRA8 `Bitmap`.
fn decode_bgra(src: &[u8], w: u32, h: u32, raw_stride: i32, fmt: VideoFormat) -> Option<Bitmap> {
    let (wu, hu) = (w as usize, h as usize);
    let bpp = match fmt {
        VideoFormat::BGRx | VideoFormat::BGRA | VideoFormat::RGBx | VideoFormat::RGBA => 4usize,
        VideoFormat::RGB => 3usize,
        _ => return None,
    };
    let row_bytes = wu.checked_mul(bpp)?;
    let stride = if raw_stride > 0 { (raw_stride as usize).max(row_bytes) } else { row_bytes };
    let needed = stride.checked_mul(hu.saturating_sub(1))?.checked_add(row_bytes)?;
    if src.len() < needed {
        return None;
    }
    let mut out = vec![0u8; wu * hu * 4];
    let dst_row_bytes = wu * 4;
    for y in 0..hu {
        let srow = &src[y * stride..y * stride + row_bytes];
        let drow = &mut out[y * dst_row_bytes..(y + 1) * dst_row_bytes];
        match fmt {
            VideoFormat::BGRA => drow.copy_from_slice(srow),
            VideoFormat::BGRx => {
                drow.copy_from_slice(srow);
                for px in drow.chunks_exact_mut(4) {
                    px[3] = 255;
                }
            }
            VideoFormat::RGBA => {
                for (s, d) in srow.chunks_exact(4).zip(drow.chunks_exact_mut(4)) {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = s[3];
                }
            }
            VideoFormat::RGBx => {
                for (s, d) in srow.chunks_exact(4).zip(drow.chunks_exact_mut(4)) {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = 255;
                }
            }
            VideoFormat::RGB => {
                for (s, d) in srow.chunks_exact(3).zip(drow.chunks_exact_mut(4)) {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = 255;
                }
            }
            _ => return None,
        }
    }
    Some(Bitmap::from_bgra(w, h, out))
}
