//! The few SPA "POD" messages a PipeWire video stream needs, built and read by hand.
//!
//! A POD is a header (body size, type) followed by the body, padded to 8 bytes. Objects
//! hold properties (key, flags, value POD); choices hold one child header and its values.

const TYPE_ID: u32 = 3;
const TYPE_INT: u32 = 4;
const TYPE_RECTANGLE: u32 = 10;
const TYPE_FRACTION: u32 = 11;
const TYPE_OBJECT: u32 = 15;
const TYPE_CHOICE: u32 = 19;

const CHOICE_RANGE: u32 = 1;
const CHOICE_ENUM: u32 = 3;
const CHOICE_FLAGS: u32 = 4;

const OBJECT_FORMAT: u32 = 0x40003;
const OBJECT_PARAM_BUFFERS: u32 = 0x40004;
const OBJECT_PARAM_META: u32 = 0x40005;

pub const PARAM_ENUM_FORMAT: u32 = 3;
pub const PARAM_FORMAT: u32 = 4;
pub const PARAM_BUFFERS: u32 = 5;
pub const PARAM_META: u32 = 6;

const FORMAT_MEDIA_TYPE: u32 = 1;
const FORMAT_MEDIA_SUBTYPE: u32 = 2;
const FORMAT_VIDEO_FORMAT: u32 = 0x20001;
const FORMAT_VIDEO_SIZE: u32 = 0x20003;
const FORMAT_VIDEO_FRAMERATE: u32 = 0x20004;

const MEDIA_TYPE_VIDEO: u32 = 2;
const MEDIA_SUBTYPE_RAW: u32 = 1;

pub const VIDEO_RGBX: u32 = 7;
pub const VIDEO_BGRX: u32 = 8;
pub const VIDEO_RGBA: u32 = 11;
pub const VIDEO_BGRA: u32 = 12;

const BUFFERS_BUFFERS: u32 = 1;
const BUFFERS_DATA_TYPE: u32 = 6;
const META_TYPE: u32 = 1;
const META_SIZE: u32 = 2;

pub const DATA_MEM_PTR: u32 = 1;
pub const DATA_MEM_FD: u32 = 2;
pub const META_HEADER: u32 = 1;
pub const META_VIDEO_CROP: u32 = 2;

/// A POD in 8-byte aligned memory, as PipeWire wants it.
pub struct Pod(Vec<u64>);

impl Pod {
    fn from_bytes(b: &[u8]) -> Self {
        let mut words = vec![0u64; b.len().div_ceil(8)];
        // SAFETY: the u64 buffer is at least b.len() bytes long.
        unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), words.as_mut_ptr() as *mut u8, b.len()) };
        Pod(words)
    }

    pub fn as_ptr(&self) -> *const u8 {
        self.0.as_ptr() as *const u8
    }

    #[cfg(test)]
    fn bytes(&self) -> &[u8] {
        // SAFETY: plain integers seen as bytes.
        unsafe { std::slice::from_raw_parts(self.0.as_ptr() as *const u8, self.0.len() * 8) }
    }
}

#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_ne_bytes());
    }
    fn pad(&mut self) {
        while self.0.len() % 8 != 0 {
            self.0.push(0);
        }
    }
    fn id(&mut self, v: u32) {
        self.u32(4);
        self.u32(TYPE_ID);
        self.u32(v);
        self.pad();
    }
    fn int(&mut self, v: i32) {
        self.u32(4);
        self.u32(TYPE_INT);
        self.u32(v as u32);
        self.pad();
    }
    /// A choice of `kind` over values of `child_type`, each `child_size` bytes.
    fn choice(&mut self, kind: u32, child_type: u32, child_size: u32, values: &[u32]) {
        let n = values.len() as u32 * 4 / child_size;
        self.u32(8 + 8 + n * child_size);
        self.u32(TYPE_CHOICE);
        self.u32(kind);
        self.u32(0);
        self.u32(child_size);
        self.u32(child_type);
        for v in values {
            self.u32(*v);
        }
        self.pad();
    }
    fn prop(&mut self, key: u32, value: impl FnOnce(&mut Writer)) {
        self.u32(key);
        self.u32(0);
        value(self);
    }
    fn object(object_type: u32, id: u32, props: impl FnOnce(&mut Writer)) -> Pod {
        let mut body = Writer::default();
        body.u32(object_type);
        body.u32(id);
        props(&mut body);
        let mut w = Writer::default();
        w.u32(body.0.len() as u32);
        w.u32(TYPE_OBJECT);
        w.0.extend_from_slice(&body.0);
        w.pad();
        Pod::from_bytes(&w.0)
    }
}

/// What we can take: raw video in one of four 4-byte layouts, any size, up to `fps`.
///
/// No DMA-BUF modifiers are offered, so the compositor sends pictures in shared memory.
pub fn enum_format(fps: u32) -> Pod {
    Writer::object(OBJECT_FORMAT, PARAM_ENUM_FORMAT, |w| {
        w.prop(FORMAT_MEDIA_TYPE, |w| w.id(MEDIA_TYPE_VIDEO));
        w.prop(FORMAT_MEDIA_SUBTYPE, |w| w.id(MEDIA_SUBTYPE_RAW));
        w.prop(FORMAT_VIDEO_FORMAT, |w| {
            w.choice(CHOICE_ENUM, TYPE_ID, 4, &[VIDEO_BGRX, VIDEO_BGRX, VIDEO_RGBX, VIDEO_BGRA, VIDEO_RGBA])
        });
        w.prop(FORMAT_VIDEO_SIZE, |w| {
            w.choice(CHOICE_RANGE, TYPE_RECTANGLE, 8, &[1920, 1080, 1, 1, 8192, 8192])
        });
        w.prop(FORMAT_VIDEO_FRAMERATE, |w| {
            w.choice(CHOICE_RANGE, TYPE_FRACTION, 8, &[fps.max(1), 1, 0, 1, 360, 1])
        });
    })
}

/// Pictures in plain or file-backed memory, 2 to 8 buffers.
pub fn buffers() -> Pod {
    Writer::object(OBJECT_PARAM_BUFFERS, PARAM_BUFFERS, |w| {
        w.prop(BUFFERS_BUFFERS, |w| w.choice(CHOICE_RANGE, TYPE_INT, 4, &[4, 2, 8]));
        w.prop(BUFFERS_DATA_TYPE, |w| {
            w.choice(CHOICE_FLAGS, TYPE_INT, 4, &[(1 << DATA_MEM_PTR) | (1 << DATA_MEM_FD)])
        });
    })
}

/// Ask for a metadata block of `meta_type` and `size` bytes on every buffer.
pub fn meta(meta_type: u32, size: u32) -> Pod {
    Writer::object(OBJECT_PARAM_META, PARAM_META, |w| {
        w.prop(META_TYPE, |w| w.id(meta_type));
        w.prop(META_SIZE, |w| w.int(size as i32));
    })
}

/// The format the compositor settled on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VideoFormat {
    pub format: u32,
    pub width: u32,
    pub height: u32,
}

fn read_u32(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).map(|s| u32::from_ne_bytes([s[0], s[1], s[2], s[3]]))
}

/// The first value of a property: itself, or the default of a choice.
fn first_value(b: &[u8], at: usize) -> Option<(u32, &[u8])> {
    let size = read_u32(b, at)? as usize;
    let ty = read_u32(b, at + 4)?;
    let body = b.get(at + 8..at + 8 + size)?;
    if ty != TYPE_CHOICE {
        return Some((ty, body));
    }
    let child_size = read_u32(body, 8)? as usize;
    let child_type = read_u32(body, 12)?;
    let first = body.get(16..16 + child_size)?;
    Some((child_type, first))
}

/// Reads a `Format` object (as handed to `param_changed`).
///
/// # Safety
/// `pod` must point to a complete POD.
pub unsafe fn parse_format(pod: *const u8) -> Option<VideoFormat> {
    if pod.is_null() {
        return None;
    }
    let size = u32::from_ne_bytes(*(pod as *const [u8; 4])) as usize;
    let all = std::slice::from_raw_parts(pod, 8 + size);
    parse_format_bytes(all)
}

fn parse_format_bytes(b: &[u8]) -> Option<VideoFormat> {
    let size = read_u32(b, 0)? as usize;
    if read_u32(b, 4)? != TYPE_OBJECT || b.len() < 8 + size || size < 8 {
        return None;
    }
    let end = 8 + size;
    let mut at = 16; // header + object type + object id
    let mut f = VideoFormat::default();
    let (mut media, mut sub) = (0, 0);
    while at + 16 <= end {
        let key = read_u32(b, at)?;
        let vsize = read_u32(b, at + 8)? as usize;
        if let Some((ty, v)) = first_value(b, at + 8) {
            match (key, ty) {
                (FORMAT_MEDIA_TYPE, TYPE_ID) => media = read_u32(v, 0)?,
                (FORMAT_MEDIA_SUBTYPE, TYPE_ID) => sub = read_u32(v, 0)?,
                (FORMAT_VIDEO_FORMAT, TYPE_ID) => f.format = read_u32(v, 0)?,
                (FORMAT_VIDEO_SIZE, TYPE_RECTANGLE) => {
                    f.width = read_u32(v, 0)?;
                    f.height = read_u32(v, 4)?;
                }
                _ => {}
            }
        }
        at += 8 + (8 + vsize).div_ceil(8) * 8;
    }
    (media == MEDIA_TYPE_VIDEO && sub == MEDIA_SUBTYPE_RAW && f.width > 0 && f.height > 0).then_some(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn objects_are_aligned_and_sized_right() {
        for pod in [enum_format(60), buffers(), meta(META_HEADER, 32)] {
            let b = pod.bytes();
            let size = read_u32(b, 0).unwrap() as usize;
            assert_eq!(read_u32(b, 4), Some(TYPE_OBJECT));
            assert_eq!(size % 8, 0, "object body is padded");
            assert!(b.len() >= 8 + size);
        }
        let m = meta(META_VIDEO_CROP, 16);
        let b = m.bytes();
        // header 8, object type/id 8, two properties of 8 + 16 bytes.
        assert_eq!(read_u32(b, 0), Some(8 + 24 + 24));
        assert_eq!(read_u32(b, 8), Some(OBJECT_PARAM_META));
        assert_eq!(read_u32(b, 12), Some(PARAM_META));
    }

    #[test]
    fn reads_back_a_format_with_choices() {
        // The offer itself parses: its choices give the defaults.
        let b = enum_format(30);
        let f = parse_format_bytes(b.bytes()).unwrap();
        assert_eq!(f, VideoFormat { format: VIDEO_BGRX, width: 1920, height: 1080 });

        // A fixed format as a compositor sends it.
        let fixed = Writer::object(OBJECT_FORMAT, PARAM_FORMAT, |w| {
            w.prop(FORMAT_MEDIA_TYPE, |w| w.id(MEDIA_TYPE_VIDEO));
            w.prop(FORMAT_MEDIA_SUBTYPE, |w| w.id(MEDIA_SUBTYPE_RAW));
            w.prop(FORMAT_VIDEO_FORMAT, |w| w.id(VIDEO_RGBX));
            w.prop(FORMAT_VIDEO_SIZE, |w| {
                w.u32(8);
                w.u32(TYPE_RECTANGLE);
                w.u32(2560);
                w.u32(1440);
            });
        });
        let f = unsafe { parse_format(fixed.as_ptr()) }.unwrap();
        assert_eq!(f, VideoFormat { format: VIDEO_RGBX, width: 2560, height: 1440 });
    }

    #[test]
    fn audio_or_broken_formats_are_refused() {
        let audio = Writer::object(OBJECT_FORMAT, PARAM_FORMAT, |w| {
            w.prop(FORMAT_MEDIA_TYPE, |w| w.id(1));
            w.prop(FORMAT_MEDIA_SUBTYPE, |w| w.id(MEDIA_SUBTYPE_RAW));
        });
        assert_eq!(parse_format_bytes(audio.bytes()), None);
        assert_eq!(parse_format_bytes(&[1, 2, 3]), None);
    }
}
