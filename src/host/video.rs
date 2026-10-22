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
}
impl Encoder {
    pub fn name(&self) -> &'static str {
        if self.codec == 0 { "bitmap" } else { "NSCodec" }
    }
    pub unsafe fn new(settings: *mut c_void) -> Result<Self, String> {
        unsafe {
            let codec = freerdp_settings_get_uint32(settings, FreeRDP_NSCodecId);
            if freerdp_settings_get_bool(settings, FreeRDP_NSCodec) == 0
                || codec == 0
                || codec > 255
            {
                return Ok(Self {
                    context: ptr::null_mut(),
                    stream: ptr::null_mut(),
                    codec: 0,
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
                let mut data = Vec::with_capacity((w * h * 4) as usize);
                for row in (0..h).rev() {
                    let at = (row * stride) as usize;
                    data.extend_from_slice(&pixels[at..at + (w * 4) as usize]);
                }
                let mut bitmap: HostBitmap = zero();
                bitmap.destLeft = x;
                bitmap.destTop = y;
                bitmap.destRight = x + w - 1;
                bitmap.destBottom = y + h - 1;
                bitmap.width = w;
                bitmap.height = h;
                bitmap.bitsPerPixel = 32;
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
