//! A PipeWire video stream through `libpipewire-0.3.so.0`, loaded only when the portal is
//! used: without PipeWire the app still starts and records an X11 screen the other way.
//!
//! PipeWire calls back on its own thread. The newest picture is copied out of the shared
//! buffer there and handed over; the capture thread takes it without waiting.

use super::pod::{self, VideoFormat};
use anl_core::PixelLayout;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::os::fd::{IntoRawFd, OwnedFd};
use std::ptr;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

type Ptr = *mut c_void;

const DIRECTION_INPUT: c_int = 0;
const FLAG_AUTOCONNECT: c_int = 1 << 0;
const FLAG_MAP_BUFFERS: c_int = 1 << 2;

pub const STATE_ERROR: i32 = -1;
pub const STATE_UNCONNECTED: i32 = 0;

const CHUNK_CORRUPTED: i32 = 1 << 0;
const HEADER_CORRUPTED: u32 = 1 << 1;

#[repr(C)]
struct SpaHook {
    link: [Ptr; 2],
    funcs: *const c_void,
    data: Ptr,
    removed: Ptr,
    private: Ptr,
}

/// `struct pw_stream_events`, version 0 (every PipeWire 0.3 and 1.x reads it).
#[repr(C)]
struct StreamEvents {
    version: u32,
    destroy: Option<unsafe extern "C" fn(Ptr)>,
    state_changed: Option<unsafe extern "C" fn(Ptr, c_int, c_int, *const c_char)>,
    control_info: Option<unsafe extern "C" fn(Ptr, u32, *const c_void)>,
    io_changed: Option<unsafe extern "C" fn(Ptr, u32, Ptr, u32)>,
    param_changed: Option<unsafe extern "C" fn(Ptr, u32, *const u8)>,
    add_buffer: Option<unsafe extern "C" fn(Ptr, Ptr)>,
    remove_buffer: Option<unsafe extern "C" fn(Ptr, Ptr)>,
    process: Option<unsafe extern "C" fn(Ptr)>,
    drained: Option<unsafe extern "C" fn(Ptr)>,
}

#[repr(C)]
struct PwBuffer {
    buffer: *mut SpaBuffer,
}

#[repr(C)]
struct SpaBuffer {
    n_metas: u32,
    n_datas: u32,
    metas: *mut SpaMeta,
    datas: *mut SpaData,
}

#[repr(C)]
struct SpaMeta {
    kind: u32,
    size: u32,
    data: Ptr,
}

#[repr(C)]
struct SpaData {
    kind: u32,
    flags: u32,
    fd: i64,
    mapoffset: u32,
    maxsize: u32,
    data: Ptr,
    chunk: *mut SpaChunk,
}

#[repr(C)]
struct SpaChunk {
    offset: u32,
    size: u32,
    stride: i32,
    flags: i32,
}

#[repr(C)]
struct MetaHeader {
    flags: u32,
    offset: u32,
    pts: i64,
    dts_offset: i64,
    seq: u64,
}

#[repr(C)]
struct MetaRegion {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

struct Api {
    _lib: libloading::Library,
    thread_loop_new: unsafe extern "C" fn(*const c_char, *const c_void) -> Ptr,
    thread_loop_get_loop: unsafe extern "C" fn(Ptr) -> Ptr,
    thread_loop_start: unsafe extern "C" fn(Ptr) -> c_int,
    thread_loop_stop: unsafe extern "C" fn(Ptr),
    thread_loop_lock: unsafe extern "C" fn(Ptr),
    thread_loop_unlock: unsafe extern "C" fn(Ptr),
    thread_loop_destroy: unsafe extern "C" fn(Ptr),
    context_new: unsafe extern "C" fn(Ptr, Ptr, usize) -> Ptr,
    context_destroy: unsafe extern "C" fn(Ptr),
    context_connect_fd: unsafe extern "C" fn(Ptr, c_int, Ptr, usize) -> Ptr,
    core_disconnect: unsafe extern "C" fn(Ptr) -> c_int,
    properties_new_string: unsafe extern "C" fn(*const c_char) -> Ptr,
    stream_new: unsafe extern "C" fn(Ptr, *const c_char, Ptr) -> Ptr,
    stream_add_listener: unsafe extern "C" fn(Ptr, *mut SpaHook, *const StreamEvents, Ptr),
    stream_connect: unsafe extern "C" fn(Ptr, c_int, u32, c_int, *const *const u8, u32) -> c_int,
    stream_update_params: unsafe extern "C" fn(Ptr, *const *const u8, u32) -> c_int,
    stream_dequeue_buffer: unsafe extern "C" fn(Ptr) -> *mut PwBuffer,
    stream_queue_buffer: unsafe extern "C" fn(Ptr, *mut PwBuffer) -> c_int,
    stream_disconnect: unsafe extern "C" fn(Ptr) -> c_int,
    stream_destroy: unsafe extern "C" fn(Ptr),
}

fn api() -> Result<&'static Api, String> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(|| unsafe { load() }).as_ref().map_err(|e| e.clone())
}

unsafe fn load() -> Result<Api, String> {
    let lib = libloading::Library::new("libpipewire-0.3.so.0").map_err(|e| format!("PipeWire: {e}"))?;
    macro_rules! sym {
        ($name:literal) => {
            *lib.get(concat!($name, "\0").as_bytes()).map_err(|e| format!("PipeWire {}: {e}", $name))?
        };
    }
    let init: unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char) = sym!("pw_init");
    init(ptr::null_mut(), ptr::null_mut());
    Ok(Api {
        thread_loop_new: sym!("pw_thread_loop_new"),
        thread_loop_get_loop: sym!("pw_thread_loop_get_loop"),
        thread_loop_start: sym!("pw_thread_loop_start"),
        thread_loop_stop: sym!("pw_thread_loop_stop"),
        thread_loop_lock: sym!("pw_thread_loop_lock"),
        thread_loop_unlock: sym!("pw_thread_loop_unlock"),
        thread_loop_destroy: sym!("pw_thread_loop_destroy"),
        context_new: sym!("pw_context_new"),
        context_destroy: sym!("pw_context_destroy"),
        context_connect_fd: sym!("pw_context_connect_fd"),
        core_disconnect: sym!("pw_core_disconnect"),
        properties_new_string: sym!("pw_properties_new_string"),
        stream_new: sym!("pw_stream_new"),
        stream_add_listener: sym!("pw_stream_add_listener"),
        stream_connect: sym!("pw_stream_connect"),
        stream_update_params: sym!("pw_stream_update_params"),
        stream_dequeue_buffer: sym!("pw_stream_dequeue_buffer"),
        stream_queue_buffer: sym!("pw_stream_queue_buffer"),
        stream_disconnect: sym!("pw_stream_disconnect"),
        stream_destroy: sym!("pw_stream_destroy"),
        _lib: lib,
    })
}

/// One picture, tightly packed (stride = width * 4).
pub struct Frame {
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub layout: PixelLayout,
}

impl Frame {
    pub fn stride(&self) -> usize {
        self.width as usize * 4
    }
}

#[derive(Default)]
struct Shared {
    latest: Mutex<Option<Frame>>,
    arrived: Condvar,
    spare: Mutex<Vec<Vec<u8>>>,
    seq: AtomicU64,
    state: AtomicI32,
    error: Mutex<Option<String>>,
}

/// What the callbacks work with; lives as long as the stream.
struct Callbacks {
    api: &'static Api,
    stream: Ptr,
    format: VideoFormat,
    shared: Arc<Shared>,
    params: Vec<pod::Pod>,
}

static EVENTS: StreamEvents = StreamEvents {
    version: 0,
    destroy: None,
    state_changed: Some(on_state_changed),
    control_info: None,
    io_changed: None,
    param_changed: Some(on_param_changed),
    add_buffer: None,
    remove_buffer: None,
    process: Some(on_process),
    drained: None,
};

unsafe extern "C" fn on_state_changed(data: Ptr, _old: c_int, state: c_int, error: *const c_char) {
    let cb = &*(data as *const Callbacks);
    cb.shared.state.store(state, Ordering::SeqCst);
    if state == STATE_ERROR {
        let msg = if error.is_null() { "stream error".to_string() } else { CStr::from_ptr(error).to_string_lossy().into_owned() };
        log::warn!("PipeWire stream: {msg}");
        *cb.shared.error.lock().unwrap() = Some(msg);
        cb.shared.arrived.notify_all();
    }
}

unsafe extern "C" fn on_param_changed(data: Ptr, id: u32, param: *const u8) {
    let cb = &mut *(data as *mut Callbacks);
    if id != pod::PARAM_FORMAT || param.is_null() {
        return;
    }
    let Some(f) = pod::parse_format(param) else { return };
    log::info!("screen share format: {}x{} (format {})", f.width, f.height, f.format);
    cb.format = f;
    cb.params = vec![
        pod::buffers(),
        pod::meta(pod::META_HEADER, std::mem::size_of::<MetaHeader>() as u32),
        pod::meta(pod::META_VIDEO_CROP, std::mem::size_of::<MetaRegion>() as u32),
    ];
    let ptrs: Vec<*const u8> = cb.params.iter().map(|p| p.as_ptr()).collect();
    (cb.api.stream_update_params)(cb.stream, ptrs.as_ptr(), ptrs.len() as u32);
}

unsafe extern "C" fn on_process(data: Ptr) {
    let cb = &mut *(data as *mut Callbacks);
    // Only the newest picture matters; older ones go straight back.
    let mut newest: *mut PwBuffer = ptr::null_mut();
    loop {
        let b = (cb.api.stream_dequeue_buffer)(cb.stream);
        if b.is_null() {
            break;
        }
        if !newest.is_null() {
            (cb.api.stream_queue_buffer)(cb.stream, newest);
        }
        newest = b;
    }
    if newest.is_null() {
        return;
    }
    copy_out(cb, (*newest).buffer);
    (cb.api.stream_queue_buffer)(cb.stream, newest);
}

fn layout_of(format: u32) -> Option<PixelLayout> {
    match format {
        pod::VIDEO_BGRX => Some(PixelLayout::Bgrx),
        pod::VIDEO_RGBX => Some(PixelLayout::Rgbx),
        pod::VIDEO_BGRA => Some(PixelLayout::Bgra),
        pod::VIDEO_RGBA => Some(PixelLayout::Rgba),
        _ => None,
    }
}

/// The part of a `w`x`h` picture a crop region names, or all of it.
fn crop_rect(region: Option<(i32, i32, u32, u32)>, w: u32, h: u32) -> (u32, u32, u32, u32) {
    match region {
        Some((x, y, cw, ch)) if cw > 0 && ch > 0 => {
            let x = (x.max(0) as u32).min(w.saturating_sub(1));
            let y = (y.max(0) as u32).min(h.saturating_sub(1));
            (x, y, cw.min(w - x), ch.min(h - y))
        }
        _ => (0, 0, w, h),
    }
}

unsafe fn copy_out(cb: &Callbacks, buf: *mut SpaBuffer) {
    if buf.is_null() || (*buf).n_datas == 0 || (*buf).datas.is_null() {
        return;
    }
    let Some(layout) = layout_of(cb.format.format) else { return };
    let mut region = None;
    for i in 0..(*buf).n_metas as usize {
        let m = &*(*buf).metas.add(i);
        if m.data.is_null() {
            continue;
        }
        if m.kind == pod::META_HEADER && m.size as usize >= std::mem::size_of::<MetaHeader>() {
            if (*(m.data as *const MetaHeader)).flags & HEADER_CORRUPTED != 0 {
                return;
            }
        } else if m.kind == pod::META_VIDEO_CROP && m.size as usize >= std::mem::size_of::<MetaRegion>() {
            let r = &*(m.data as *const MetaRegion);
            region = Some((r.x, r.y, r.width, r.height));
        }
    }
    let d = &*(*buf).datas;
    if d.data.is_null() || d.chunk.is_null() {
        return;
    }
    let chunk = &*d.chunk;
    // An empty chunk carries only a cursor move or nothing new.
    if chunk.size == 0 || chunk.flags & CHUNK_CORRUPTED != 0 {
        return;
    }
    let (w, h) = (cb.format.width, cb.format.height);
    let stride = if chunk.stride > 0 { chunk.stride as usize } else { w as usize * 4 };
    let (x, y, cw, ch) = crop_rect(region, w, h);
    let offset = chunk.offset as usize % d.maxsize.max(1) as usize;
    let need = offset + stride * (y + ch - 1) as usize + (x + cw) as usize * 4;
    if cw == 0 || ch == 0 || need > d.maxsize as usize {
        return;
    }
    let src = (d.data as *const u8).add(offset);
    let row = cw as usize * 4;
    let mut out = cb.shared.spare.lock().unwrap().pop().unwrap_or_default();
    out.resize(row * ch as usize, 0);
    for r in 0..ch as usize {
        let from = src.add((y as usize + r) * stride + x as usize * 4);
        ptr::copy_nonoverlapping(from, out.as_mut_ptr().add(r * row), row);
    }
    let frame = Frame { data: out, width: cw, height: ch, layout };
    let old = cb.shared.latest.lock().unwrap().replace(frame);
    if let Some(o) = old {
        cb.shared.spare.lock().unwrap().push(o.data);
    }
    cb.shared.seq.fetch_add(1, Ordering::SeqCst);
    cb.shared.arrived.notify_all();
}

/// A connected PipeWire stream of one screen or window.
pub struct PwStream {
    api: &'static Api,
    thread_loop: Ptr,
    context: Ptr,
    core: Ptr,
    stream: Ptr,
    hook: Box<SpaHook>,
    callbacks: Box<Callbacks>,
    shared: Arc<Shared>,
}

unsafe impl Send for PwStream {}

impl PwStream {
    /// Connects to `node` on the PipeWire remote `fd` that the portal opened.
    pub fn connect(fd: OwnedFd, node: u32, fps: u32) -> Result<Self, String> {
        let api = api()?;
        let shared = Arc::new(Shared::default());
        unsafe {
            let thread_loop = (api.thread_loop_new)(c"anl-pipewire".as_ptr(), ptr::null());
            if thread_loop.is_null() {
                return Err("pw_thread_loop_new failed".into());
            }
            let context = (api.context_new)((api.thread_loop_get_loop)(thread_loop), ptr::null_mut(), 0);
            if context.is_null() {
                (api.thread_loop_destroy)(thread_loop);
                return Err("pw_context_new failed".into());
            }
            if (api.thread_loop_start)(thread_loop) < 0 {
                (api.context_destroy)(context);
                (api.thread_loop_destroy)(thread_loop);
                return Err("pw_thread_loop_start failed".into());
            }
            let mut s = PwStream {
                api,
                thread_loop,
                context,
                core: ptr::null_mut(),
                stream: ptr::null_mut(),
                hook: Box::new(std::mem::zeroed()),
                callbacks: Box::new(Callbacks {
                    api,
                    stream: ptr::null_mut(),
                    format: VideoFormat::default(),
                    shared: shared.clone(),
                    params: Vec::new(),
                }),
                shared,
            };
            (api.thread_loop_lock)(thread_loop);
            let result = s.start(fd, node, fps);
            (api.thread_loop_unlock)(thread_loop);
            result.map(|_| s)
        }
    }

    /// Called with the loop locked.
    unsafe fn start(&mut self, fd: OwnedFd, node: u32, fps: u32) -> Result<(), String> {
        let api = self.api;
        // The core owns the descriptor from here on.
        self.core = (api.context_connect_fd)(self.context, fd.into_raw_fd(), ptr::null_mut(), 0);
        if self.core.is_null() {
            return Err("pw_context_connect_fd failed".into());
        }
        let props = (api.properties_new_string)(c"media.type=Video media.category=Capture media.role=Screen".as_ptr());
        self.stream = (api.stream_new)(self.core, c"AnL Record".as_ptr(), props);
        if self.stream.is_null() {
            return Err("pw_stream_new failed".into());
        }
        self.callbacks.stream = self.stream;
        let data = &mut *self.callbacks as *mut Callbacks as Ptr;
        (api.stream_add_listener)(self.stream, &mut *self.hook, &EVENTS, data);
        let offer = pod::enum_format(fps);
        let params = [offer.as_ptr()];
        let r = (api.stream_connect)(self.stream, DIRECTION_INPUT, node, FLAG_AUTOCONNECT | FLAG_MAP_BUFFERS, params.as_ptr(), 1);
        if r < 0 {
            return Err(format!("pw_stream_connect failed ({r})"));
        }
        Ok(())
    }

    /// Takes the newest picture, if one arrived since the last call. Waits up to `wait`.
    pub fn take(&self, wait: Duration) -> Option<Frame> {
        let mut slot = self.shared.latest.lock().unwrap();
        if slot.is_none() && !wait.is_zero() {
            slot = self.shared.arrived.wait_timeout(slot, wait).unwrap().0;
        }
        slot.take()
    }

    /// Gives a picture's memory back for the next one.
    pub fn recycle(&self, frame: Frame) {
        let mut spare = self.shared.spare.lock().unwrap();
        if spare.len() < 3 {
            spare.push(frame.data);
        }
    }

    pub fn state(&self) -> i32 {
        self.shared.state.load(Ordering::SeqCst)
    }

    pub fn error(&self) -> Option<String> {
        self.shared.error.lock().unwrap().clone()
    }

    pub fn frames_seen(&self) -> u64 {
        self.shared.seq.load(Ordering::SeqCst)
    }
}

impl Drop for PwStream {
    fn drop(&mut self) {
        let api = self.api;
        unsafe {
            (api.thread_loop_lock)(self.thread_loop);
            if !self.stream.is_null() {
                (api.stream_disconnect)(self.stream);
                (api.stream_destroy)(self.stream);
            }
            if !self.core.is_null() {
                (api.core_disconnect)(self.core);
            }
            (api.thread_loop_unlock)(self.thread_loop);
            (api.thread_loop_stop)(self.thread_loop);
            (api.context_destroy)(self.context);
            (api.thread_loop_destroy)(self.thread_loop);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_regions_stay_inside_the_picture() {
        assert_eq!(crop_rect(None, 1920, 1080), (0, 0, 1920, 1080));
        assert_eq!(crop_rect(Some((0, 0, 0, 0)), 1920, 1080), (0, 0, 1920, 1080));
        assert_eq!(crop_rect(Some((100, 50, 800, 600)), 1920, 1080), (100, 50, 800, 600));
        assert_eq!(crop_rect(Some((1800, 1000, 800, 600)), 1920, 1080), (1800, 1000, 120, 80));
        assert_eq!(crop_rect(Some((-5, -5, 100, 100)), 1920, 1080), (0, 0, 100, 100));
    }

    #[test]
    fn known_layouts() {
        assert_eq!(layout_of(pod::VIDEO_BGRX), Some(PixelLayout::Bgrx));
        assert_eq!(layout_of(pod::VIDEO_RGBA), Some(PixelLayout::Rgba));
        assert_eq!(layout_of(2), None);
    }
}
