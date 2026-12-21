//! Screen sharing through the desktop portal (`org.freedesktop.portal.ScreenCast`), the way
//! every Wayland desktop lets an app see the screen.
//!
//! The first time, the desktop asks which screen to share. The answer is remembered (a
//! restore token per monitor number), so later recordings of that monitor start without
//! asking again.

use super::pw::{Frame, PwStream, STATE_ERROR, STATE_UNCONNECTED};
use crate::Poll;
use anl_core::i18n::{fill, tr, Text};
use anl_core::{CpuFrame, Error, Result};
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::{PersistMode, ResponseError, Session};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The monitor with this number in the app's list.
    Monitor(u32),
    Window,
}

fn token_file() -> PathBuf {
    anl_core::AppSettings::default_path().with_file_name("screen-share.txt")
}

/// Remembered portal answers: one line "monitor token" each.
fn load_tokens() -> BTreeMap<u32, String> {
    std::fs::read_to_string(token_file())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(' ')?;
            Some((k.parse().ok()?, v.trim().to_string()))
        })
        .filter(|(_, v)| !v.is_empty())
        .collect()
}

fn save_token(monitor: u32, token: Option<&str>) {
    let mut all = load_tokens();
    match token {
        Some(t) => {
            all.insert(monitor, t.to_string());
        }
        None => {
            all.remove(&monitor);
        }
    }
    let text: String = all.iter().map(|(k, v)| format!("{k} {v}\n")).collect();
    let path = token_file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(&path, text) {
        log::warn!("screen share choice not saved: {e}");
    }
}

fn portal_error(e: ashpd::Error) -> Error {
    match e {
        ashpd::Error::Response(ResponseError::Cancelled) => Error::msg(tr(Text::ShareRefused)),
        ashpd::Error::PortalNotFound(_) => Error::msg(tr(Text::NoScreenShare)),
        e => Error::msg(fill(Text::ShareFailed, &[&e])),
    }
}

struct Started {
    proxy: Screencast,
    session: Session<Screencast>,
    fd: std::os::fd::OwnedFd,
    node: u32,
}

async fn start(kind: Kind, cursor: bool) -> std::result::Result<Started, ashpd::Error> {
    let proxy = Screencast::new().await?;
    let cursor_mode = if cursor
        && proxy
            .available_cursor_modes()
            .await
            .map(|m| m.contains(CursorMode::EMBEDDED))
            .unwrap_or(false)
    {
        CursorMode::EMBEDDED
    } else {
        CursorMode::HIDDEN
    };
    let session = proxy.create_session(Default::default()).await?;
    let (sources, token, persist) = match kind {
        Kind::Monitor(m) => (SourceType::MONITOR, load_tokens().remove(&m), PersistMode::ExplicitlyRevoked),
        // A window is a different one next time: always ask.
        Kind::Window => (SourceType::WINDOW, None, PersistMode::DoNot),
    };
    let mut options = SelectSourcesOptions::default()
        .set_cursor_mode(cursor_mode)
        .set_sources(sources)
        .set_multiple(false);
    // Remembering needs version 4 of the portal.
    if proxy.version() >= 4 {
        options = options.set_persist_mode(persist).set_restore_token(token.as_deref());
    }
    proxy.select_sources(&session, options).await?.response()?;
    let response = proxy.start(&session, None, Default::default()).await?.response()?;
    if let Kind::Monitor(m) = kind {
        if proxy.version() >= 4 {
            save_token(m, response.restore_token());
        }
    }
    let stream = response
        .streams()
        .first()
        .ok_or(ashpd::Error::Response(ResponseError::Cancelled))?;
    let node = stream.pipe_wire_node_id();
    log::info!("screen share started: node {node}, size {:?}, source {:?}", stream.size(), stream.source_type());
    let fd = proxy.open_pipe_wire_remote(&session, Default::default()).await?;
    Ok(Started { proxy, session, fd, node })
}

/// One shared screen or window, cropped to a region if asked.
pub struct PortalCapture {
    stream: Option<PwStream>,
    session: Option<Session<Screencast>>,
    _proxy: Screencast,
    current: Option<Frame>,
    crop: Option<(u32, u32, u32, u32)>,
    kind: Kind,
}

impl PortalCapture {
    pub fn open(kind: Kind, cursor: bool, fps: u32, crop: Option<(u32, u32, u32, u32)>) -> Result<Self> {
        let started = futures_lite::future::block_on(start(kind, cursor)).map_err(portal_error)?;
        let stream = PwStream::connect(started.fd, started.node, fps).map_err(|e| Error::msg(fill(Text::ShareFailed, &[&e])))?;
        Ok(Self {
            stream: Some(stream),
            session: Some(started.session),
            _proxy: started.proxy,
            current: None,
            crop,
            kind,
        })
    }

    pub fn has_frame(&self) -> bool {
        self.current.is_some()
    }

    /// Size of what `frame` gives (after the region crop).
    pub fn size(&self) -> (u32, u32) {
        match (&self.current, self.crop) {
            (Some(f), Some(c)) => clamp_crop(c, f.width, f.height).map(|c| (c.2, c.3)).unwrap_or((f.width, f.height)),
            (Some(f), None) => (f.width, f.height),
            (None, Some(c)) => (c.2, c.3),
            (None, None) => (0, 0),
        }
    }

    pub fn poll(&mut self, timeout_ms: u32) -> Result<Poll> {
        let Some(stream) = &self.stream else { return Ok(Poll::Lost) };
        let state = stream.state();
        if state == STATE_ERROR || (state == STATE_UNCONNECTED && stream.frames_seen() > 0) {
            // The user pressed "stop sharing", or the screen or window went away.
            return Err(Error::msg(match (self.kind, stream.error()) {
                (Kind::Window, _) => tr(Text::WindowClosed).to_string(),
                (_, Some(e)) => fill(Text::ShareFailed, &[&e]),
                (_, None) => tr(Text::ShareRefused).to_string(),
            }));
        }
        match stream.take(Duration::from_millis(timeout_ms as u64)) {
            Some(f) => {
                if let Some(old) = self.current.replace(f) {
                    stream.recycle(old);
                }
                Ok(Poll::NewFrame)
            }
            None => Ok(Poll::NoChange),
        }
    }

    pub fn frame(&self) -> Option<CpuFrame<'_>> {
        let f = self.current.as_ref()?;
        let (x, y, w, h) = match self.crop {
            Some(c) => clamp_crop(c, f.width, f.height)?,
            None => (0, 0, f.width, f.height),
        };
        let start = y as usize * f.stride() + x as usize * 4;
        Some(CpuFrame { data: &f.data[start..], stride: f.stride(), width: w, height: h, layout: f.layout })
    }

    /// Waits for the first picture (the compositor needs a moment after the dialog).
    pub fn wait_first(&mut self, limit: Duration) -> Result<()> {
        let until = Instant::now() + limit;
        while !self.has_frame() && Instant::now() < until {
            self.poll(100)?;
        }
        Ok(())
    }
}

/// A region (x, y, w, h) inside a `w`x`h` picture, or None if nothing of it is inside.
fn clamp_crop((x, y, w, h): (u32, u32, u32, u32), fw: u32, fh: u32) -> Option<(u32, u32, u32, u32)> {
    if x >= fw || y >= fh {
        return None;
    }
    let (w, h) = (w.min(fw - x), h.min(fh - y));
    (w >= 2 && h >= 2).then_some((x, y, w, h))
}

impl Drop for PortalCapture {
    fn drop(&mut self) {
        // The stream first, then the session the desktop shows as "sharing".
        self.stream = None;
        if let Some(s) = self.session.take() {
            let _ = futures_lite::future::block_on(s.close());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_are_kept_inside_the_shared_picture() {
        assert_eq!(clamp_crop((0, 0, 800, 600), 1920, 1080), Some((0, 0, 800, 600)));
        assert_eq!(clamp_crop((1500, 900, 800, 600), 1920, 1080), Some((1500, 900, 420, 180)));
        assert_eq!(clamp_crop((1919, 0, 800, 600), 1920, 1080), None);
        assert_eq!(clamp_crop((2000, 0, 10, 10), 1920, 1080), None);
    }
}
