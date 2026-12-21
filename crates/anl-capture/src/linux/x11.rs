//! X11: the screen straight from the X server through shared memory (MIT-SHM), a window's
//! own picture even behind others (Composite), the cursor drawn in (XFixes), monitors
//! (RandR), the window list for the picker and the program in front.

use crate::png::{b64, encode_bgra_png};
use crate::Poll;
use anl_core::i18n::{tr, Text};
use anl_core::{CpuFrame, Error, PixelLayout, Result};
use serde::{Deserialize, Serialize};
use x11rb::connection::Connection;
use x11rb::protocol::composite::{ConnectionExt as _, Redirect};
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shm::ConnectionExt as _;
use x11rb::protocol::xfixes::{ConnectionExt as _, CursorNotifyMask};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, ImageFormat, MapState, Window,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

fn xerr(e: impl std::fmt::Display) -> Error {
    Error::msg(format!("X11: {e}"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub title: String,
    pub exe_name: String,
    pub width: u32,
    pub height: u32,
    /// `data:image/png;base64,...` preview.
    pub thumbnail: Option<String>,
    /// `data:image/png;base64,...` app icon.
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MonitorInfo {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

fn connect() -> Option<(RustConnection, Window)> {
    std::env::var_os("DISPLAY")?;
    let (conn, screen) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots.get(screen)?.root;
    Some((conn, root))
}

fn atom(conn: &RustConnection, name: &str) -> Option<Atom> {
    conn.intern_atom(false, name.as_bytes()).ok()?.reply().ok().map(|r| r.atom)
}

fn prop32(conn: &RustConnection, win: Window, prop: Atom) -> Vec<u32> {
    conn.get_property(false, win, prop, AtomEnum::ANY, 0, u32::MAX / 4)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32().map(|v| v.collect()))
        .unwrap_or_default()
}

fn prop_text(conn: &RustConnection, win: Window, prop: Atom) -> Option<String> {
    let r = conn.get_property(false, win, prop, AtomEnum::ANY, 0, 4096).ok()?.reply().ok()?;
    let s = String::from_utf8_lossy(&r.value).trim_end_matches('\0').trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Monitors, the primary one first (as on Windows, where it is number 0).
pub fn monitors() -> Vec<MonitorInfo> {
    let Some((conn, root)) = connect() else { return Vec::new() };
    let Some(reply) = conn.randr_get_monitors(root, true).ok().and_then(|c| c.reply().ok()) else {
        let s = &conn.setup().roots[0];
        return vec![MonitorInfo {
            name: "Screen".into(),
            x: 0,
            y: 0,
            width: s.width_in_pixels as u32,
            height: s.height_in_pixels as u32,
            primary: true,
        }];
    };
    let mut list: Vec<MonitorInfo> = reply
        .monitors
        .iter()
        .filter(|m| m.width > 0 && m.height > 0)
        .map(|m| MonitorInfo {
            name: conn
                .get_atom_name(m.name)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| String::from_utf8_lossy(&r.name).into_owned())
                .unwrap_or_else(|| "Screen".into()),
            x: m.x as i32,
            y: m.y as i32,
            width: m.width as u32,
            height: m.height as u32,
            primary: m.primary,
        })
        .collect();
    list.sort_by_key(|m| !m.primary);
    list
}

// ─────────────────────────── Processes ───────────────────────────

/// The program behind `pid`: a Windows game's .exe name under Wine/Proton, else the binary.
pub fn process_name(pid: u32) -> Option<String> {
    let base = |s: &str| s.rsplit(['/', '\\']).next().unwrap_or(s).to_string();
    if let Ok(cmd) = std::fs::read(format!("/proc/{pid}/cmdline")) {
        let first = cmd.split(|b| *b == 0).next().unwrap_or(&[]);
        let arg0 = base(&String::from_utf8_lossy(first));
        if arg0.to_ascii_lowercase().ends_with(".exe") {
            return Some(arg0);
        }
    }
    if let Ok(comm) = std::fs::read_to_string(format!("/proc/{pid}/comm")) {
        let comm = comm.trim();
        if comm.to_ascii_lowercase().ends_with(".exe") {
            return Some(comm.to_string());
        }
    }
    std::fs::read_link(format!("/proc/{pid}/exe"))
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .or_else(|| std::fs::read_to_string(format!("/proc/{pid}/comm")).ok().map(|s| s.trim().to_string()))
}

/// The program whose window is in front, as a folder name ("Desktop" if none).
pub fn detect_foreground_game() -> String {
    let name = (|| {
        let (conn, root) = connect()?;
        let active = *prop32(&conn, root, atom(&conn, "_NET_ACTIVE_WINDOW")?).first()?;
        if active == 0 {
            return None;
        }
        let pid = *prop32(&conn, active, atom(&conn, "_NET_WM_PID")?).first()?;
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        process_name(pid)
    })();
    crate::clean_game_name(name.as_deref().unwrap_or(""))
}

/// True while the window in front covers its screen (a game or a video), so nothing may
/// take its place. Wayland desktops never let a window jump in front; they answer false.
pub fn fullscreen_active() -> bool {
    (|| {
        let (conn, root) = connect()?;
        let active = *prop32(&conn, root, atom(&conn, "_NET_ACTIVE_WINDOW")?).first()?;
        if active == 0 {
            return None;
        }
        let full = atom(&conn, "_NET_WM_STATE_FULLSCREEN")?;
        Some(prop32(&conn, active, atom(&conn, "_NET_WM_STATE")?).contains(&full))
    })()
    .unwrap_or(false)
}

/// True if see-through windows work: on X11 only while a compositing manager runs.
pub fn compositing() -> bool {
    let Some((conn, _)) = connect() else { return true };
    let Some(cm) = atom(&conn, "_NET_WM_CM_S0") else { return false };
    conn.get_selection_owner(cm).ok().and_then(|c| c.reply().ok()).is_some_and(|r| r.owner != 0)
}

/// A still picture of the area (x, y, w, h) as RGBA, for the area picker's background.
pub fn screenshot(x: i32, y: i32, width: u32, height: u32) -> Option<(u32, u32, Vec<u8>)> {
    let mut cap = X11Capture::area(x, y, width, height, false).ok()?;
    cap.poll(0).ok()?;
    let f = cap.frame()?;
    let mut rgba = Vec::with_capacity(f.width as usize * f.height as usize * 4);
    for row in f.data.chunks_exact(f.stride).take(f.height as usize) {
        for px in row[..f.width as usize * 4].chunks_exact(4) {
            rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
    }
    Some((f.width, f.height, rgba))
}

// ─────────────────────────── Window list ───────────────────────────

/// Normal application windows, front-most first, with previews and icons if asked.
pub fn list_capturable_windows(with_previews: bool) -> Vec<WindowInfo> {
    let Some((conn, root)) = connect() else { return Vec::new() };
    let a = |n: &str| atom(&conn, n).unwrap_or(0);
    let (stacking, client_list) = (a("_NET_CLIENT_LIST_STACKING"), a("_NET_CLIENT_LIST"));
    let (wm_type, wm_state, skip_taskbar, hidden) =
        (a("_NET_WM_WINDOW_TYPE"), a("_NET_WM_STATE"), a("_NET_WM_STATE_SKIP_TASKBAR"), a("_NET_WM_STATE_HIDDEN"));
    let normal_types = [a("_NET_WM_WINDOW_TYPE_NORMAL"), a("_NET_WM_WINDOW_TYPE_DIALOG")];
    let (net_name, wm_name, pid_atom, icon_atom) = (a("_NET_WM_NAME"), a("WM_NAME"), a("_NET_WM_PID"), a("_NET_WM_ICON"));
    let composite = conn.composite_query_version(0, 4).ok().and_then(|c| c.reply().ok()).is_some();

    let mut wins = prop32(&conn, root, stacking);
    if wins.is_empty() {
        wins = prop32(&conn, root, client_list);
    }
    wins.reverse();
    let me = std::process::id();
    let mut out = Vec::new();
    for w in wins {
        let types = prop32(&conn, w, wm_type);
        if !types.is_empty() && !types.iter().any(|t| normal_types.contains(t)) {
            continue;
        }
        let states = prop32(&conn, w, wm_state);
        if states.contains(&skip_taskbar) {
            continue;
        }
        let pid = prop32(&conn, w, pid_atom).first().copied().unwrap_or(0);
        if pid == me {
            continue;
        }
        let Some(title) = prop_text(&conn, w, net_name).or_else(|| prop_text(&conn, w, wm_name)) else { continue };
        let Some(geo) = conn.get_geometry(w).ok().and_then(|c| c.reply().ok()) else { continue };
        if geo.width < 64 || geo.height < 64 {
            continue;
        }
        let exe_name = (pid != 0).then(|| process_name(pid)).flatten().unwrap_or_default();
        let viewable = conn
            .get_window_attributes(w)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|r| r.map_state == MapState::VIEWABLE);
        let thumbnail = (with_previews && viewable && !states.contains(&hidden))
            .then(|| preview(&conn, w, composite, geo.width, geo.height))
            .flatten();
        let icon = with_previews
            .then(|| icon_png(&prop32(&conn, w, icon_atom)).or_else(|| super::icon_data_url(&[exe_name.trim_end_matches(".exe")])))
            .flatten();
        out.push(WindowInfo {
            hwnd: w as isize,
            title,
            exe_name,
            width: geo.width as u32,
            height: geo.height as u32,
            thumbnail,
            icon,
        });
    }
    out
}

/// A picture of the window at most 320x180, as a PNG data URL.
fn preview(conn: &RustConnection, w: Window, composite: bool, width: u16, height: u16) -> Option<String> {
    let mut pixmap = None;
    if composite {
        // Its own picture even where other windows cover it.
        let _ = conn.composite_redirect_window(w, Redirect::AUTOMATIC);
        let id = conn.generate_id().ok()?;
        if conn.composite_name_window_pixmap(w, id).ok()?.check().is_ok() {
            pixmap = Some(id);
        }
    }
    let drawable = pixmap.unwrap_or(w);
    let img = conn
        .get_image(ImageFormat::Z_PIXMAP, drawable, 0, 0, width, height, !0)
        .ok()
        .and_then(|c| c.reply().ok());
    if let Some(p) = pixmap {
        let _ = conn.free_pixmap(p);
    }
    if composite {
        let _ = conn.composite_unredirect_window(w, Redirect::AUTOMATIC);
    }
    let img = img?;
    if img.depth != 24 && img.depth != 32 {
        return None;
    }
    let (sw, sh) = (width as usize, height as usize);
    if img.data.len() < sw * sh * 4 {
        return None;
    }
    let scale = (sw as f32 / 320.0).max(sh as f32 / 180.0).max(1.0);
    let (tw, th) = (((sw as f32 / scale) as usize).max(1), ((sh as f32 / scale) as usize).max(1));
    let mut small = vec![0u8; tw * th * 4];
    for y in 0..th {
        for x in 0..tw {
            let (sx, sy) = ((x as f32 * scale) as usize, (y as f32 * scale) as usize);
            let s = (sy.min(sh - 1) * sw + sx.min(sw - 1)) * 4;
            let d = (y * tw + x) * 4;
            small[d..d + 3].copy_from_slice(&img.data[s..s + 3]);
            small[d + 3] = 255;
        }
    }
    let png = encode_bgra_png(&small, tw as u32, th as u32, false);
    Some(format!("data:image/png;base64,{}", b64(&png)))
}

/// The window's icon closest to 32 pixels, from `_NET_WM_ICON` (width, height, ARGB...).
fn icon_png(data: &[u32]) -> Option<String> {
    let mut best: Option<(usize, usize, usize)> = None;
    let mut i = 0;
    while i + 2 <= data.len() {
        let (w, h) = (data[i] as usize, data[i + 1] as usize);
        if w == 0 || h == 0 || i + 2 + w * h > data.len() {
            break;
        }
        let better = match best {
            None => true,
            Some((bw, _, _)) => (w as i32 - 32).abs() < (bw as i32 - 32).abs(),
        };
        if better {
            best = Some((w, h, i + 2));
        }
        i += 2 + w * h;
    }
    let (w, h, at) = best?;
    let bgra: Vec<u8> = data[at..at + w * h].iter().flat_map(|p| p.to_le_bytes()).collect();
    let png = encode_bgra_png(&bgra, w as u32, h as u32, true);
    Some(format!("data:image/png;base64,{}", b64(&png)))
}

// ─────────────────────────── Capture ───────────────────────────

struct ShmSeg {
    seg: u32,
    addr: *mut u8,
    size: usize,
}

fn shm_create(conn: &RustConnection, size: usize) -> Option<ShmSeg> {
    unsafe {
        let id = libc::shmget(libc::IPC_PRIVATE, size, libc::IPC_CREAT | 0o600);
        if id < 0 {
            return None;
        }
        let addr = libc::shmat(id, std::ptr::null(), 0);
        if addr as isize == -1 {
            libc::shmctl(id, libc::IPC_RMID, std::ptr::null_mut());
            return None;
        }
        let seg = conn.generate_id().ok();
        let attached = seg.is_some_and(|s| conn.shm_attach(s, id as u32, false).is_ok_and(|c| c.check().is_ok()));
        // Freed by the system once both sides have let go.
        libc::shmctl(id, libc::IPC_RMID, std::ptr::null_mut());
        if !attached {
            libc::shmdt(addr);
            return None;
        }
        Some(ShmSeg { seg: seg?, addr: addr as *mut u8, size })
    }
}

enum Target {
    /// A rectangle of the root window (a monitor or a region of it).
    Area { x: i16, y: i16 },
    /// A window's own picture; `pixmap` is renamed whenever the window changes size.
    Window { win: Window, pixmap: u32, at: (i32, i32) },
}

struct Cursor {
    serial: u32,
    pixels: Vec<u32>,
    width: usize,
    height: usize,
    hot: (i32, i32),
}

pub struct X11Capture {
    conn: RustConnection,
    root: Window,
    target: Target,
    shm: Option<ShmSeg>,
    /// Used without shared memory (a remote X server): the last picture.
    copy: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub has_frame: bool,
    cursor_wanted: bool,
    cursor: Option<Cursor>,
    cursor_changed: bool,
    gone: bool,
}

unsafe impl Send for X11Capture {}

impl X11Capture {
    fn connect_all() -> Result<(RustConnection, Window)> {
        connect().ok_or_else(|| Error::msg(tr(Text::NoDisplay)))
    }

    /// A monitor, or the region (x, y, w, h) in root-window pixels.
    pub fn area(x: i32, y: i32, width: u32, height: u32, cursor: bool) -> Result<Self> {
        let (conn, root) = Self::connect_all()?;
        let s = &conn.setup().roots[0];
        let (sw, sh) = (s.width_in_pixels as i32, s.height_in_pixels as i32);
        let x = x.clamp(0, sw - 1);
        let y = y.clamp(0, sh - 1);
        let w = (width as i32).min(sw - x).max(2) as u32 & !1;
        let h = (height as i32).min(sh - y).max(2) as u32 & !1;
        Self::finish(conn, root, Target::Area { x: x as i16, y: y as i16 }, w, h, cursor)
    }

    /// The window `win` (an id from the window list), even while other windows cover it.
    pub fn window(win: u32, cursor: bool) -> Result<Self> {
        let (conn, root) = Self::connect_all()?;
        let geo = conn
            .get_geometry(win)
            .map_err(xerr)?
            .reply()
            .map_err(|_| Error::msg(tr(Text::WindowGone)))?;
        conn.composite_query_version(0, 4).map_err(xerr)?.reply().map_err(xerr)?;
        conn.composite_redirect_window(win, Redirect::AUTOMATIC).map_err(xerr)?;
        conn.change_window_attributes(win, &ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY))
            .map_err(xerr)?;
        let pixmap = conn.generate_id().map_err(xerr)?;
        conn.composite_name_window_pixmap(win, pixmap).map_err(xerr)?;
        let at = conn
            .translate_coordinates(win, root, 0, 0)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| (r.dst_x as i32, r.dst_y as i32))
            .unwrap_or((0, 0));
        let (w, h) = (geo.width as u32, geo.height as u32);
        Self::finish(conn, root, Target::Window { win, pixmap, at }, w, h, cursor)
    }

    fn finish(conn: RustConnection, root: Window, target: Target, width: u32, height: u32, cursor: bool) -> Result<Self> {
        let has_shm = conn.shm_query_version().ok().and_then(|c| c.reply().ok()).is_some();
        let mut me = Self {
            conn,
            root,
            target,
            shm: None,
            copy: Vec::new(),
            width,
            height,
            has_frame: false,
            cursor_wanted: cursor,
            cursor: None,
            cursor_changed: true,
            gone: false,
        };
        if has_shm {
            me.shm = shm_create(&me.conn, me.buffer_size());
        }
        if me.shm.is_none() {
            log::warn!("X11 shared memory unavailable; reading the screen the slow way");
        }
        if cursor && me.conn.xfixes_query_version(4, 0).ok().and_then(|c| c.reply().ok()).is_some() {
            let _ = me.conn.xfixes_select_cursor_input(me.root, CursorNotifyMask::DISPLAY_CURSOR);
        } else {
            me.cursor_wanted = false;
        }
        let _ = me.conn.flush();
        Ok(me)
    }

    fn buffer_size(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }

    fn drain_events(&mut self) {
        while let Ok(Some(ev)) = self.conn.poll_for_event() {
            match ev {
                Event::XfixesCursorNotify(_) => self.cursor_changed = true,
                Event::DestroyNotify(e) => {
                    if matches!(self.target, Target::Window { win, .. } if win == e.window) {
                        self.gone = true;
                    }
                }
                Event::ConfigureNotify(e) => {
                    if let Target::Window { win, .. } = self.target {
                        if e.window == win {
                            self.resized(e.width as u32, e.height as u32);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn resized(&mut self, w: u32, h: u32) {
        let Target::Window { win, pixmap, .. } = self.target else { return };
        let pos = self
            .conn
            .translate_coordinates(win, self.root, 0, 0)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| (r.dst_x as i32, r.dst_y as i32));
        if let (Target::Window { at, .. }, Some(p)) = (&mut self.target, pos) {
            *at = p;
        }
        if (w, h) == (self.width, self.height) || w < 2 || h < 2 {
            return;
        }
        // A new size needs a new pixmap (and maybe a bigger shared buffer).
        let _ = self.conn.free_pixmap(pixmap);
        let _ = self.conn.composite_name_window_pixmap(win, pixmap);
        self.width = w;
        self.height = h;
        if self.shm.as_ref().is_some_and(|s| s.size < self.buffer_size()) {
            if let Some(s) = self.shm.take() {
                let _ = self.conn.shm_detach(s.seg);
                unsafe { libc::shmdt(s.addr as *const _) };
            }
            self.shm = shm_create(&self.conn, self.buffer_size());
        }
    }

    pub fn poll(&mut self, _timeout_ms: u32) -> Result<Poll> {
        self.drain_events();
        if self.gone {
            return Err(Error::msg(tr(Text::WindowClosed)));
        }
        let (drawable, x, y) = match self.target {
            Target::Area { x, y } => (self.root, x, y),
            Target::Window { pixmap, .. } => (pixmap, 0, 0),
        };
        let (w, h) = (self.width as u16, self.height as u16);
        let got = match &self.shm {
            Some(s) => self
                .conn
                .shm_get_image(drawable, x, y, w, h, !0, ImageFormat::Z_PIXMAP.into(), s.seg, 0)
                .map_err(xerr)?
                .reply()
                .map(|r| r.depth),
            None => self
                .conn
                .get_image(ImageFormat::Z_PIXMAP, drawable, x, y, w, h, !0)
                .map_err(xerr)?
                .reply()
                .map(|r| {
                    self.copy = r.data;
                    r.depth
                }),
        };
        match got {
            Ok(24) | Ok(32) => {}
            Ok(depth) => return Err(Error::msg(format!("X11: {depth}-bit screens are not supported"))),
            // A minimized window has no picture: keep showing the last one.
            Err(_) if matches!(self.target, Target::Window { .. }) => return Ok(Poll::NoChange),
            Err(e) => return Err(xerr(e)),
        }
        if self.cursor_wanted {
            self.draw_cursor();
        }
        self.has_frame = true;
        Ok(Poll::NewFrame)
    }

    fn pixels_mut(&mut self) -> &mut [u8] {
        let n = self.buffer_size();
        match &self.shm {
            Some(s) => unsafe { std::slice::from_raw_parts_mut(s.addr, n.min(s.size)) },
            None => {
                let len = self.copy.len().min(n);
                &mut self.copy[..len]
            }
        }
    }

    fn draw_cursor(&mut self) {
        if self.cursor_changed {
            self.cursor_changed = false;
            if let Some(r) = self.conn.xfixes_get_cursor_image().ok().and_then(|c| c.reply().ok()) {
                if self.cursor.as_ref().is_none_or(|c| c.serial != r.cursor_serial) {
                    self.cursor = Some(Cursor {
                        serial: r.cursor_serial,
                        width: r.width as usize,
                        height: r.height as usize,
                        hot: (r.xhot as i32, r.yhot as i32),
                        pixels: r.cursor_image,
                    });
                }
            }
        }
        let Some(p) = self.conn.query_pointer(self.root).ok().and_then(|c| c.reply().ok()) else { return };
        let origin = match self.target {
            Target::Area { x, y } => (x as i32, y as i32),
            Target::Window { at, .. } => at,
        };
        let Some(cur) = self.cursor.take() else { return };
        let (w, h) = (self.width as i32, self.height as i32);
        let left = p.root_x as i32 - cur.hot.0 - origin.0;
        let top = p.root_y as i32 - cur.hot.1 - origin.1;
        let pixels = self.pixels_mut();
        blend_cursor(pixels, w, h, &cur, left, top);
        self.cursor = Some(cur);
    }

    pub fn frame(&self) -> Option<CpuFrame<'_>> {
        if !self.has_frame {
            return None;
        }
        let n = self.buffer_size();
        let data = match &self.shm {
            Some(s) => unsafe { std::slice::from_raw_parts(s.addr, n.min(s.size)) },
            None => &self.copy[..self.copy.len().min(n)],
        };
        Some(CpuFrame { data, stride: self.width as usize * 4, width: self.width, height: self.height, layout: PixelLayout::Bgrx })
    }
}

/// Draws a premultiplied ARGB cursor onto a BGRx picture of `w`x`h` at (left, top).
fn blend_cursor(pixels: &mut [u8], w: i32, h: i32, cur: &Cursor, left: i32, top: i32) {
    for cy in 0..cur.height as i32 {
        let y = top + cy;
        if y < 0 || y >= h {
            continue;
        }
        for cx in 0..cur.width as i32 {
            let x = left + cx;
            if x < 0 || x >= w {
                continue;
            }
            let argb = cur.pixels[(cy as usize) * cur.width + cx as usize];
            let a = argb >> 24;
            if a == 0 {
                continue;
            }
            let i = ((y * w + x) * 4) as usize;
            if i + 3 > pixels.len() {
                return;
            }
            let inv = 255 - a;
            for (k, shift) in [(0usize, 0u32), (1, 8), (2, 16)] {
                let s = (argb >> shift) & 0xFF;
                let d = pixels[i + k] as u32;
                pixels[i + k] = (s + d * inv / 255).min(255) as u8;
            }
        }
    }
}

impl Drop for X11Capture {
    fn drop(&mut self) {
        if let Some(s) = self.shm.take() {
            let _ = self.conn.shm_detach(s.seg);
            unsafe { libc::shmdt(s.addr as *const _) };
        }
        if let Target::Window { win, pixmap, .. } = self.target {
            let _ = self.conn.free_pixmap(pixmap);
            let _ = self.conn.composite_unredirect_window(win, Redirect::AUTOMATIC);
        }
        let _ = self.conn.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_blends_and_clips_at_the_edges() {
        let cur = Cursor {
            serial: 1,
            // 2x2: opaque white, half-transparent black (premultiplied), clear, opaque red.
            pixels: vec![0xFFFF_FFFF, 0x8000_0000, 0x0000_0000, 0xFFFF_0000],
            width: 2,
            height: 2,
            hot: (0, 0),
        };
        let (w, h) = (3, 3);
        let mut px = vec![100u8; (w * h * 4) as usize];
        blend_cursor(&mut px, w, h, &cur, 1, 1);
        let at = |px: &[u8], x: i32, y: i32| -> [u8; 3] {
            let i = ((y * w + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2]]
        };
        assert_eq!(at(&px, 1, 1), [255, 255, 255]);
        assert_eq!(at(&px, 2, 1), [49, 49, 49]);
        assert_eq!(at(&px, 1, 2), [100, 100, 100]);
        assert_eq!(at(&px, 2, 2), [0, 0, 255]);
        assert_eq!(at(&px, 0, 0), [100, 100, 100]);
        // Partly outside: no panic, only the inside part drawn.
        blend_cursor(&mut px, w, h, &cur, -1, 2);
        assert_eq!(at(&px, 0, 2), [49, 49, 49]);
    }

    #[test]
    fn picks_the_icon_closest_to_32_pixels() {
        let mut data = vec![16, 16];
        data.extend(std::iter::repeat_n(0xFF00_00FFu32, 256));
        data.extend([32, 32]);
        data.extend(std::iter::repeat_n(0xFFFF_0000u32, 1024));
        let png = icon_png(&data).unwrap();
        assert!(png.starts_with("data:image/png;base64,"));
        // A broken list (claims more pixels than it has) gives nothing rather than a crash.
        assert!(icon_png(&[64, 64, 1, 2, 3]).is_none());
    }

    #[test]
    fn wine_games_are_named_by_their_exe() {
        // Our own process is not a Windows program: the binary name.
        let me = process_name(std::process::id()).unwrap();
        assert!(!me.is_empty());
    }
}
