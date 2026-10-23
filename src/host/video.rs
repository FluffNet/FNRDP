//! Encode surface tiles with the system FreeRDP NSCodec implementation.
use super::*;
unsafe extern "C" {
    fn nsc_context_new() -> *mut c_void;
    fn nsc_context_free(context: *mut c_void);
    fn nsc_context_set_parameters(context: *mut c_void, key: u32, value: u32) -> i32;
    fn nsc_compose_message(
        context: *mut c_void,
        stream: *mut HostStream,
        pixels: *const u8,
        width: u32,
        height: u32,
        stride: u32,
    ) -> i32;
    fn Stream_New(buffer: *mut u8, size: usize) -> *mut HostStream;
    fn Stream_Free(stream: *mut HostStream, free: i32);
}
pub struct Encoder {
    context: *mut c_void,
    stream: *mut HostStream,
    codec: u16,
    depth: u32,
}
fn bitmap_rows(pixels: &[u8], width: u32, height: u32, stride: u32, depth: u32) -> Vec<u8> {
    let bytes = depth.div_ceil(8) as usize;
    let row_bytes = (width as usize * bytes).next_multiple_of(4);
    let mut data = vec![0; row_bytes * height as usize];
    for row in 0..height as usize {
        for x in 0..width as usize {
            let source = (height as usize - row - 1) * stride as usize + x * 4;
            let pixel = &pixels[source..source + 4];
            let at = row * row_bytes + x * bytes;
            match depth {
                15 | 16 => {
                    let [b, g, r, _] = <[u8; 4]>::try_from(pixel).unwrap();
                    let color = if depth == 16 {
                        (u16::from(r >> 3) << 11) | (u16::from(g >> 2) << 5) | u16::from(b >> 3)
                    } else {
                        (u16::from(r >> 3) << 10) | (u16::from(g >> 3) << 5) | u16::from(b >> 3)
                    };
                    data[at..at + 2].copy_from_slice(&color.to_le_bytes());
                }
                24 | 32 => data[at..at + bytes].copy_from_slice(&pixel[..bytes]),
                _ => unreachable!("validated bitmap depth"),
            }
        }
    }
    data
}
impl Encoder {
    pub fn name(&self) -> &'static str {
        if self.codec == 0 { "bitmap" } else { "NSCodec" }
    }
    pub unsafe fn new(settings: *mut c_void) -> Result<Self, String> {
        unsafe {
            let codec = freerdp_settings_get_uint32(settings, FreeRDP_NSCodecId);
            let depth = freerdp_settings_get_uint32(settings, FreeRDP_ColorDepth);
            if freerdp_settings_get_bool(settings, FreeRDP_NSCodec) == 0
                || codec == 0
                || codec > 255
            {
                if ![15, 16, 24, 32].contains(&depth) {
                    return Err(format!("Unsupported classic bitmap color depth: {depth}"));
                }
                eprintln!("Classic bitmap encoding: {depth} bits per pixel");
                if freerdp_settings_get_uint32(settings, FreeRDP_SelectedProtocol) == 0 {
                    // FreeRDP otherwise adds NO_BITMAP_COMPRESSION_HDR even to
                    // these uncompressed rectangles. Old mstsc rejects that
                    // compressed-only flag on a raw bitmap.
                    freerdp_settings_set_bool(settings, FreeRDP_NoBitmapCompressionHeader, 0);
                }
                return Ok(Self {
                    context: ptr::null_mut(),
                    stream: ptr::null_mut(),
                    codec: 0,
                    depth,
                });
            }
            let context = nsc_context_new();
            let stream = Stream_New(ptr::null_mut(), 65536);
            if context.is_null() || stream.is_null() {
                if !context.is_null() {
                    nsc_context_free(context);
                }
                if !stream.is_null() {
                    Stream_Free(stream, 1);
                }
                return Err("Cannot allocate the surface encoder".into());
            }
            let encoder = Self {
                context,
                stream,
                codec: codec as u16,
                depth,
            };
            if nsc_context_set_parameters(context, 3, PIXEL_FORMAT_BGRX32) == 0
                || nsc_context_set_parameters(context, 0, 1) == 0
                || nsc_context_set_parameters(context, 1, 0) == 0
            {
                return Err("Cannot configure the surface encoder".into());
            }
            Ok(encoder)
        }
    }
    pub unsafe fn send(
        &mut self,
        peer: *mut HostPeer,
        rect: (u32, u32, u32, u32),
        pixels: &[u8],
        stride: u32,
    ) -> bool {
        unsafe {
            let (x, y, w, h) = rect;
            if self.codec == 0 {
                // Classic bitmap rows run from bottom to top. This fallback also
                // accepts NLA clients that do not offer a surface codec.
                let mut data = bitmap_rows(pixels, w, h, stride, self.depth);
                let mut bitmap: HostBitmap = zero();
                bitmap.destLeft = x;
                bitmap.destTop = y;
                bitmap.destRight = x + w - 1;
                bitmap.destBottom = y + h - 1;
                bitmap.width = w;
                bitmap.height = h;
                bitmap.bitsPerPixel = self.depth;
                bitmap.bitmapLength = data.len() as u32;
                bitmap.bitmapDataStream = data.as_mut_ptr();
                let mut update: HostBitmapUpdate = zero();
                update.number = 1;
                update.rectangles = &mut bitmap;
                let target = (*(*peer).context.cast::<HostContext>()).update;
                return (*target)
                    .BitmapUpdate
                    .is_some_and(|send| send((*peer).context, &update) != 0);
            }
            (*self.stream).pointer = (*self.stream).buffer;
            if nsc_compose_message(self.context, self.stream, pixels.as_ptr(), w, h, stride) == 0 {
                return false;
            }
            let mut command: HostSurfaceBits = zero();
            command.cmdType = 1;
            command.destLeft = x;
            command.destTop = y;
            command.destRight = x + w;
            command.destBottom = y + h;
            command.bmp.bpp = 32;
            command.bmp.codecID = self.codec;
            command.bmp.width = w as u16;
            command.bmp.height = h as u16;
            command.bmp.bitmapDataLength =
                (*self.stream).pointer.offset_from((*self.stream).buffer) as u32;
            command.bmp.bitmapData = (*self.stream).buffer;
            command.skipCompression = 1;
            let update = (*(*peer).context.cast::<HostContext>()).update;
            (*update)
                .SurfaceBits
                .is_some_and(|send| send((*peer).context, &command) != 0)
        }
    }
}
impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            if !self.context.is_null() {
                nsc_context_free(self.context);
            }
            if !self.stream.is_null() {
                Stream_Free(self.stream, 1);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raw_legacy_bitmaps_do_not_advertise_a_compressed_bitmap_header() {
        unsafe extern "C" {
            fn freerdp_settings_new(flags: u32) -> *mut c_void;
            fn freerdp_settings_free(settings: *mut c_void);
        }
        unsafe {
            for protocol in [0, 1] {
                let settings = freerdp_settings_new(1);
                assert!(!settings.is_null());
                freerdp_settings_set_uint32(settings, FreeRDP_SelectedProtocol, protocol);
                freerdp_settings_set_uint32(settings, FreeRDP_ColorDepth, 16);
                freerdp_settings_set_bool(settings, FreeRDP_NSCodec, 0);
                freerdp_settings_set_bool(settings, FreeRDP_NoBitmapCompressionHeader, 1);
                let encoder = Encoder::new(settings).unwrap();
                assert_eq!(encoder.depth, 16);
                assert_eq!(freerdp_settings_get_bool(settings, FreeRDP_NoBitmapCompressionHeader), i32::from(protocol != 0));
                drop(encoder);
                freerdp_settings_free(settings);
            }
        }
    }
    #[test]
    fn classic_bitmaps_use_negotiated_depth_bottom_up_rows_and_padding() {
        let pixels = [0, 0, 255, 0, 99, 99, 99, 0, 0, 255, 0, 0];
        assert_eq!(bitmap_rows(&pixels, 1, 2, 8, 24), [0, 255, 0, 0, 0, 0, 255, 0]);
        assert_eq!(bitmap_rows(&pixels, 1, 2, 8, 16), [0xe0, 7, 0, 0, 0, 0xf8, 0, 0]);
        assert_eq!(bitmap_rows(&pixels, 1, 2, 8, 15), [0xe0, 3, 0, 0, 0, 0x7c, 0, 0]);
        assert_eq!(bitmap_rows(&pixels, 1, 2, 8, 32), [0, 255, 0, 0, 0, 0, 255, 0]);
    }
}
