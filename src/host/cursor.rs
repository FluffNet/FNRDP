//! Public PipeWire cursor metadata to standard RDP pointer updates. No cursor
//! position is sent back to the client, so its locally responsive pointer stays
//! independent of video latency. Readers exist only while capturing a session.
use crate::rdp::abi::*;
use std::{
    ffi::{c_char, c_void},
    ptr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shape {
    pub width: u16,
    pub height: u16,
    pub x: u16,
    pub y: u16,
    /// Straight-alpha BGRA, top row first.
    pub pixels: Vec<u8>,
}
const MAX_EDGE: usize = 384;
const META_LIMIT: usize = MAX_EDGE * MAX_EDGE * 4
    + std::mem::size_of::<SpaCursorHeader>()
    + std::mem::size_of::<SpaCursorBitmap>();

fn record<T: Copy>(bytes: &[u8], offset: usize) -> Option<T> {
    let end = offset.checked_add(std::mem::size_of::<T>())?;
    if end > bytes.len() {
        return None;
    }
    Some(unsafe { ptr::read_unaligned(bytes.as_ptr().add(offset).cast::<T>()) })
}
/// Validate every metadata offset before reading pixels. A missing bitmap is a
/// position-only update, which must retain the previously advertised shape.
fn decode(bytes: &[u8]) -> Option<(bool, Option<Shape>)> {
    let c: SpaCursorHeader = record(bytes, 0)?;
    if c.id == 0 {
        return Some((false, None));
    }
    if c.bitmap_offset == 0 {
        return Some((true, None));
    }
    let start = c.bitmap_offset as usize;
    if start < std::mem::size_of::<SpaCursorHeader>() {
        return None;
    }
    let b: SpaCursorBitmap = record(bytes, start)?;
    if b.format == 0 {
        return Some((true, None));
    }
    let (w, h) = (b.size.width as usize, b.size.height as usize);
    if b.offset == 0 || w == 0 || h == 0 {
        return Some((
            true,
            Some(Shape {
                width: 0,
                height: 0,
                x: 0,
                y: 0,
                pixels: vec![],
            }),
        ));
    }
    if w > MAX_EDGE
        || h > MAX_EDGE
        || b.stride < 0
        || (b.stride as usize) < w * 4
        || (b.offset as usize) < std::mem::size_of::<SpaCursorBitmap>()
        || ![SPA_VIDEO_FORMAT_RGBA, SPA_VIDEO_FORMAT_BGRA].contains(&b.format)
    {
        return None;
    }
    let pixels = start.checked_add(b.offset as usize)?;
    let stride = b.stride as usize;
    let end = pixels
        .checked_add((h - 1).checked_mul(stride)?)?
        .checked_add(w * 4)?;
    if end > bytes.len() {
        return None;
    }
    let mut out = Vec::with_capacity(w * h * 4);
    for row in 0..h {
        for p in bytes[pixels + row * stride..pixels + row * stride + w * 4].chunks_exact(4) {
            let alpha = p[3] as u32;
            let straight = |v: u8| {
                (v as u32 * 255 + alpha / 2)
                    .checked_div(alpha)
                    .unwrap_or(0)
                    .min(255) as u8
            };
            let (r, b) = if b.format == SPA_VIDEO_FORMAT_RGBA {
                (p[0], p[2])
            } else {
                (p[2], p[0])
            };
            out.extend_from_slice(&[straight(b), straight(p[1]), straight(r), p[3]]);
        }
    }
    Some((
        true,
        Some(Shape {
            width: w as u16,
            height: h as u16,
            x: c.hotspot.x.clamp(0, w as i32 - 1) as u16,
            y: c.hotspot.y.clamp(0, h as i32 - 1) as u16,
            pixels: out,
        }),
    ))
}

#[link(name = "pipewire-0.3")]
unsafe extern "C" {
    fn pw_init(argc: *mut i32, argv: *mut *mut *mut c_char);
    fn pw_thread_loop_new(name: *const c_char, properties: *const c_void) -> *mut c_void;
    fn pw_thread_loop_get_loop(loop_: *mut c_void) -> *mut c_void;
    fn pw_thread_loop_start(loop_: *mut c_void) -> i32;
    fn pw_thread_loop_stop(loop_: *mut c_void);
    fn pw_thread_loop_destroy(loop_: *mut c_void);
    fn pw_properties_new(key: *const c_char, ...) -> *mut c_void;
    fn pw_stream_new_simple(
        loop_: *mut c_void,
        name: *const c_char,
        properties: *mut c_void,
        events: *const PwCursorEvents,
        data: *mut c_void,
    ) -> *mut c_void;
    fn pw_stream_connect(
        stream: *mut c_void,
        direction: u32,
        target: u32,
        flags: u32,
        params: *const *const c_void,
        count: u32,
    ) -> i32;
    fn pw_stream_update_params(
        stream: *mut c_void,
        params: *const *const c_void,
        count: u32,
    ) -> i32;
    fn pw_stream_dequeue_buffer(stream: *mut c_void) -> *mut PwCursorBuffer;
    fn pw_stream_queue_buffer(stream: *mut c_void, buffer: *mut PwCursorBuffer) -> i32;
    fn pw_stream_destroy(stream: *mut c_void);
}
/// Small SPA object encoder. u64 storage keeps the required eight-byte alignment.
fn pod(object: u32, id: u32, properties: &[(u32, u32, u32)]) -> Vec<u64> {
    let mut words = vec![0u32, SPA_TYPE_Object, object, id];
    for &(key, kind, value) in properties {
        words.extend_from_slice(&[key, 0, 4, kind, value, 0]);
    }
    words[0] = (words.len() * 4 - 8) as u32;
    words
        .chunks_exact(2)
        .map(|w| {
            u64::from_ne_bytes(
                [w[0].to_ne_bytes(), w[1].to_ne_bytes()]
                    .concat()
                    .try_into()
                    .unwrap(),
            )
        })
        .collect()
}
#[derive(Default)]
struct Latest {
    seen: bool,
    visible: bool,
    shape: Option<Arc<Shape>>,
}
struct State {
    stream: *mut c_void,
    latest: Mutex<Latest>,
}
pub struct Reader {
    loop_: *mut c_void,
    stream: *mut c_void,
    state: Box<State>,
    _events: Box<PwCursorEvents>,
}
unsafe extern "C" fn changed(_: *mut c_void, _: i32, state: i32, error: *const c_char) {
    if state < 0 && !error.is_null() {
        eprintln!(
            "Cursor metadata unavailable: {}",
            unsafe { std::ffi::CStr::from_ptr(error) }.to_string_lossy()
        );
    }
}
unsafe extern "C" fn param(data: *mut c_void, id: u32, value: *const c_void) {
    if id != SPA_PARAM_Format || value.is_null() {
        return;
    }
    let state = unsafe { &*data.cast::<State>() };
    let mut words = vec![
        0,
        SPA_TYPE_Object,
        SPA_TYPE_OBJECT_ParamMeta,
        SPA_PARAM_Meta,
        SPA_PARAM_META_type,
        0,
        4,
        SPA_TYPE_Id,
        SPA_META_Cursor,
        0,
        SPA_PARAM_META_size,
        0,
        28,
        SPA_TYPE_Choice,
        SPA_CHOICE_Range,
        0,
        4,
        SPA_TYPE_Int,
        META_LIMIT as u32,
        (std::mem::size_of::<SpaCursorHeader>() + std::mem::size_of::<SpaCursorBitmap>()) as u32,
        META_LIMIT as u32,
        0,
    ];
    words[0] = (words.len() * 4 - 8) as u32;
    let object: Vec<u64> = words
        .chunks_exact(2)
        .map(|w| {
            u64::from_ne_bytes(
                [w[0].to_ne_bytes(), w[1].to_ne_bytes()]
                    .concat()
                    .try_into()
                    .unwrap(),
            )
        })
        .collect();
    let params = [object.as_ptr().cast::<c_void>()];
    unsafe {
        pw_stream_update_params(state.stream, params.as_ptr(), 1);
    }
}
unsafe extern "C" fn process(data: *mut c_void) {
    let state = unsafe { &*data.cast::<State>() };
    for _ in 0..8 {
        let buffer = unsafe { pw_stream_dequeue_buffer(state.stream) };
        if buffer.is_null() {
            break;
        }
        let spa = unsafe { (*buffer).buffer };
        if !spa.is_null() {
            let spa = unsafe { &*spa };
            if spa.n_metas <= 64 && !spa.metas.is_null() {
                for m in unsafe { std::slice::from_raw_parts(spa.metas, spa.n_metas as usize) } {
                    if m.r#type != SPA_META_Cursor
                        || m.data.is_null()
                        || m.size as usize > META_LIMIT
                    {
                        continue;
                    }
                    let bytes =
                        unsafe { std::slice::from_raw_parts(m.data.cast::<u8>(), m.size as usize) };
                    if let Some((visible, shape)) = decode(bytes) {
                        let mut latest = state.latest.lock().unwrap_or_else(|p| p.into_inner());
                        latest.seen = true;
                        latest.visible = visible;
                        if let Some(shape) = shape {
                            latest.shape = Some(Arc::new(shape));
                        }
                    }
                }
            }
        }
        unsafe {
            pw_stream_queue_buffer(state.stream, buffer);
        }
    }
}
impl Reader {
    pub fn new(node: u32) -> Result<Self, String> {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| unsafe {
            pw_init(ptr::null_mut(), ptr::null_mut());
        });
        unsafe {
            let loop_ = pw_thread_loop_new(c"FNRDP pointer metadata".as_ptr(), ptr::null());
            if loop_.is_null() {
                return Err("Cannot create cursor event loop".into());
            }
            let mut events: Box<PwCursorEvents> = Box::new(std::mem::zeroed());
            events.state_changed = Some(changed);
            events.param_changed = Some(param);
            events.process = Some(process);
            let mut state = Box::new(State {
                stream: ptr::null_mut(),
                latest: Mutex::default(),
            });
            let props = pw_properties_new(
                c"media.type".as_ptr(),
                c"Video".as_ptr(),
                c"media.category".as_ptr(),
                c"Capture".as_ptr(),
                c"media.role".as_ptr(),
                c"Screen".as_ptr(),
                ptr::null::<c_char>(),
            );
            let stream = pw_stream_new_simple(
                pw_thread_loop_get_loop(loop_),
                c"FNRDP cursor".as_ptr(),
                props,
                &*events,
                (&mut *state as *mut State).cast(),
            );
            if stream.is_null() {
                pw_thread_loop_destroy(loop_);
                return Err("Cannot create cursor stream".into());
            }
            state.stream = stream;
            let reader = Self {
                loop_,
                stream,
                state,
                _events: events,
            };
            let mut format = pod(
                SPA_TYPE_OBJECT_Format,
                SPA_PARAM_EnumFormat,
                &[
                    (SPA_FORMAT_mediaType, SPA_TYPE_Id, SPA_MEDIA_TYPE_video),
                    (SPA_FORMAT_mediaSubtype, SPA_TYPE_Id, SPA_MEDIA_SUBTYPE_raw),
                    (SPA_FORMAT_VIDEO_format, SPA_TYPE_Id, SPA_VIDEO_FORMAT_BGRx),
                ],
            );
            if std::env::var("FNRDP_HOST_DMABUF").as_deref()==Ok("1") {
                // The metadata observer never reads video bytes. Accept the
                // same DMA-BUF format as the image consumer instead of
                // forcing a second CPU readback merely to observe the cursor.
                format.extend([
                    u64::from(SPA_FORMAT_VIDEO_modifier) | (u64::from(SPA_POD_PROP_FLAG_MANDATORY)<<32),
                    8 | (u64::from(SPA_TYPE_Long)<<32), super::desktop::capture_modifier(),
                ]);
                format[0]+=24;
            }
            let formats = [format.as_ptr().cast::<c_void>()];
            // Metadata is mapped by PipeWire; video payload need not be mapped
            // or copied by this reader. The existing capture owns the image.
            if pw_stream_connect(
                stream,
                PW_DIRECTION_INPUT,
                node,
                PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_DONT_RECONNECT,
                formats.as_ptr(),
                1,
            ) < 0
                || pw_thread_loop_start(loop_) < 0
            {
                return Err("Cannot connect cursor metadata".into());
            }
            Ok(reader)
        }
    }
    pub fn current(&self) -> Option<Option<Arc<Shape>>> {
        let latest = self.state.latest.lock().unwrap_or_else(|p| p.into_inner());
        if !latest.seen || (latest.visible && latest.shape.is_none()) {
            return None;
        }
        Some(if latest.visible {
            latest.shape.clone()
        } else {
            None
        })
    }
}
pub fn select(readers: impl IntoIterator<Item = Option<Option<Arc<Shape>>>>) -> Option<Arc<Shape>> {
    let mut any = false;
    let mut all_known = true;
    for state in readers {
        match state {
            Some(Some(shape)) => return Some(shape),
            Some(None) => any = true,
            None => all_known = false,
        }
    }
    if !any || !all_known {
        return None;
    }
    static BLANK: std::sync::LazyLock<Arc<Shape>> = std::sync::LazyLock::new(|| {
        Arc::new(Shape {
            width: 0,
            height: 0,
            x: 0,
            y: 0,
            pixels: vec![],
        })
    });
    Some(BLANK.clone())
}
impl Drop for Reader {
    fn drop(&mut self) {
        unsafe {
            pw_thread_loop_stop(self.loop_);
            pw_stream_destroy(self.stream);
            pw_thread_loop_destroy(self.loop_);
        }
    }
}

#[derive(Default)]
pub struct Sender {
    last: Option<Arc<Shape>>,
    outside_since: Option<Instant>,
}
impl Sender {
    pub unsafe fn send(&mut self, context: *mut Context, shape: Arc<Shape>) -> bool {
        unsafe {
            // Separate capture loops can report leaving the source output
            // before entering the destination. Avoid a blank cursor flash in
            // that short handover while preserving deliberate hidden cursors.
            if shape.width == 0 || shape.height == 0 {
                if self
                    .outside_since
                    .get_or_insert_with(Instant::now)
                    .elapsed()
                    < Duration::from_millis(50)
                {
                    return true;
                }
            } else {
                self.outside_since = None;
            }
            if self.last.as_deref() == Some(shape.as_ref()) {
                return true;
            }
            let update = (*context.cast::<HostContext>()).update;
            let pointer = (*update).pointer;
            if pointer.is_null() {
                return true;
            }
            let ok = if shape.width == 0 || shape.height == 0 {
                let mut p: HostPointerSystem = std::mem::zeroed();
                p.r#type = 0;
                (*pointer)
                    .PointerSystem
                    .is_some_and(|f| f(context, &p) != 0)
            } else {
                let flags =
                    freerdp_settings_get_uint32((*context).settings, FreeRDP_LargePointerFlag);
                let edge = if flags & LARGE_POINTER_FLAG_384x384 != 0
                    && (*pointer).PointerLarge.is_some()
                {
                    MAX_EDGE
                } else if flags & LARGE_POINTER_FLAG_96x96 != 0 {
                    96
                } else {
                    32
                };
                let (w, h, x, y, mut xor, mut and) = encode(&shape, edge);
                if xor.len() > u16::MAX as usize {
                    let mut p: HostPointerLarge = std::mem::zeroed();
                    p.xorBpp = 32;
                    p.width = w;
                    p.height = h;
                    p.hotSpotX = x;
                    p.hotSpotY = y;
                    p.lengthXorMask = xor.len() as u32;
                    p.lengthAndMask = and.len() as u32;
                    p.xorMaskData = xor.as_mut_ptr();
                    p.andMaskData = and.as_mut_ptr();
                    (*pointer).PointerLarge.is_some_and(|f| f(context, &p) != 0)
                } else {
                    let mut p: HostPointerNew = std::mem::zeroed();
                    p.xorBpp = 32;
                    let c = &mut p.colorPtrAttr;
                    c.width = w;
                    c.height = h;
                    c.hotSpotX = x;
                    c.hotSpotY = y;
                    c.lengthXorMask = xor.len() as u16;
                    c.lengthAndMask = and.len() as u16;
                    c.xorMaskData = xor.as_mut_ptr();
                    c.andMaskData = and.as_mut_ptr();
                    (*pointer).PointerNew.is_some_and(|f| f(context, &p) != 0)
                }
            };
            if ok {
                self.last = Some(shape);
            }
            ok
        }
    }
}
fn encode(shape: &Shape, edge: usize) -> (u16, u16, u16, u16, Vec<u8>, Vec<u8>) {
    let (sw, sh) = (shape.width as usize, shape.height as usize);
    let max = sw.max(sh);
    let (w, h) = if max > edge {
        ((sw * edge / max).max(1), (sh * edge / max).max(1))
    } else {
        (sw, sh)
    };
    let mut xor = vec![0; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let source = (y * sh / h * sw + x * sw / w) * 4;
            let target = ((h - 1 - y) * w + x) * 4;
            xor[target..target + 4].copy_from_slice(&shape.pixels[source..source + 4]);
        }
    }
    (
        w as u16,
        h as u16,
        (shape.x as usize * w / sw) as u16,
        (shape.y as usize * h / sh) as u16,
        xor,
        vec![0; w.div_ceil(16) * 2 * h],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Vec<u8> {
        let mut c: SpaCursorHeader = unsafe { std::mem::zeroed() };
        c.id = 1;
        c.hotspot.x = 2;
        c.hotspot.y = -1;
        c.bitmap_offset = std::mem::size_of::<SpaCursorHeader>() as u32;
        let mut b: SpaCursorBitmap = unsafe { std::mem::zeroed() };
        b.format = SPA_VIDEO_FORMAT_RGBA;
        b.size.width = 1;
        b.size.height = 2;
        b.stride = 8;
        b.offset = std::mem::size_of::<SpaCursorBitmap>() as u32;
        let mut bytes = Vec::new();
        unsafe {
            bytes.extend_from_slice(std::slice::from_raw_parts(
                (&c as *const SpaCursorHeader).cast(),
                std::mem::size_of::<SpaCursorHeader>(),
            ));
            bytes.extend_from_slice(std::slice::from_raw_parts(
                (&b as *const SpaCursorBitmap).cast(),
                std::mem::size_of::<SpaCursorBitmap>(),
            ));
        }
        bytes.extend_from_slice(&[40, 20, 10, 128, 0, 0, 0, 0, 1, 2, 3, 255]);
        bytes
    }
    #[test]
    fn metadata_alpha_stride_hotspot_and_position_only_updates() {
        let bytes = fixture();
        let (_, shape) = decode(&bytes).unwrap();
        let shape = shape.unwrap();
        assert_eq!((shape.width, shape.height, shape.x, shape.y), (1, 2, 0, 0));
        assert_eq!(shape.pixels, [20, 40, 80, 128, 3, 2, 1, 255]);
        let mut position = bytes.clone();
        position[std::mem::offset_of!(SpaCursorHeader, bitmap_offset)..][..4]
            .copy_from_slice(&0u32.to_ne_bytes());
        assert_eq!(decode(&position), Some((true, None)));
        position[..4].copy_from_slice(&0u32.to_ne_bytes());
        assert_eq!(decode(&position), Some((false, None)));
    }
    #[test]
    fn metadata_rejects_truncation_overflow_dimensions_and_stride() {
        let bytes = fixture();
        assert!(decode(&bytes[..bytes.len() - 1]).is_none());
        assert!(decode(&bytes[..3]).is_none());
        let bitmap = std::mem::size_of::<SpaCursorHeader>();
        for (offset, value) in [
            (
                std::mem::offset_of!(SpaCursorHeader, bitmap_offset),
                u32::MAX,
            ),
            (
                bitmap + std::mem::offset_of!(SpaCursorBitmap, offset),
                u32::MAX,
            ),
            (
                bitmap + std::mem::offset_of!(SpaCursorBitmap, stride),
                u32::MAX,
            ),
            (
                bitmap + std::mem::offset_of!(SpaCursorBitmap, size),
                u32::MAX,
            ),
        ] {
            let mut invalid = bytes.clone();
            invalid[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
            assert!(decode(&invalid).is_none());
        }
    }
    #[test]
    fn rdp_bottom_up_masks_and_legacy_size_fallback() {
        let shape = decode(&fixture()).unwrap().1.unwrap();
        let (w, h, _, _, xor, and) = encode(&shape, 96);
        assert_eq!((w, h), (1, 2));
        assert_eq!(xor, [3, 2, 1, 255, 20, 40, 80, 128]);
        assert_eq!(and.len(), 4);
        let large = Shape {
            width: 256,
            height: 128,
            x: 128,
            y: 64,
            pixels: vec![255; 256 * 128 * 4],
        };
        let (w, h, x, y, xor, and) = encode(&large, 32);
        assert_eq!((w, h, x, y), (32, 16, 16, 8));
        assert_eq!(xor.len(), 32 * 16 * 4);
        assert_eq!(and.len(), 32 / 8 * 16);
        let (_, _, _, _, xor, _) = encode(&large, 96);
        assert!(xor.len() <= u16::MAX as usize);
    }
    #[test]
    fn encoded_pointer_roundtrips_through_system_freerdp_decoder() {
        let shape = decode(&fixture()).unwrap().1.unwrap();
        let (w, h, _, _, xor, and) = encode(&shape, 96);
        let mut decoded = vec![0; shape.pixels.len()];
        let palette: Palette = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            freerdp_image_copy_from_pointer_data(
                decoded.as_mut_ptr(),
                PIXEL_FORMAT_BGRA32,
                w as u32 * 4,
                0,
                0,
                w as u32,
                h as u32,
                xor.as_ptr(),
                xor.len() as u32,
                and.as_ptr(),
                and.len() as u32,
                32,
                &palette,
            )
        };
        assert_ne!(ok, 0);
        assert_eq!(decoded, shape.pixels);
    }
    #[test]
    fn spa_objects_have_aligned_property_values() {
        let p = pod(
            SPA_TYPE_OBJECT_ParamMeta,
            SPA_PARAM_Meta,
            &[(SPA_PARAM_META_type, SPA_TYPE_Id, SPA_META_Cursor)],
        );
        let bytes = unsafe { std::slice::from_raw_parts(p.as_ptr().cast::<u8>(), p.len() * 8) };
        assert_eq!(record::<u32>(bytes, 0), Some((bytes.len() - 8) as u32));
        assert_eq!(record::<u32>(bytes, 32), Some(SPA_META_Cursor));
    }
    #[test]
    fn selects_visible_monitor_and_hides_only_when_all_readers_agree() {
        let shape = Arc::new(decode(&fixture()).unwrap().1.unwrap());
        assert!(select([None, Some(None)]).is_none());
        assert_eq!(select([Some(None), Some(None)]).unwrap().width, 0);
        assert_eq!(
            select([Some(None), Some(Some(shape.clone()))]).unwrap(),
            shape
        );
    }
}
