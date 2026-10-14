//! Remote cursor protocol and pixel decoding stay in Rust.
use super::*;
#[repr(C)]
struct Cursor {
    base: Pointer,
    pixels: *mut Vec<u8>,
}
pub unsafe fn register(ctx: *mut Context) {
    unsafe {
        let mut p: Pointer = zero();
        p.size = std::mem::size_of::<Cursor>();
        p.New = Some(new);
        p.Free = Some(free_cursor);
        p.Set = Some(set);
        p.SetNull = Some(hide);
        p.SetDefault = Some(default);
        graphics_register_pointer((*ctx).graphics, &p);
    }
}
unsafe extern "C" fn new(ctx: *mut Context, base: *mut Pointer) -> i32 {
    unsafe {
        let p = &mut *base.cast::<Cursor>();
        p.pixels = ptr::null_mut();
        if !crate::clipboard::dimensions(p.base.width as i32, p.base.height as i32, 0) {
            return 0;
        }
        let mut pixels = vec![0; p.base.width as usize * p.base.height as usize * 4];
        let ok = freerdp_image_copy_from_pointer_data(
            pixels.as_mut_ptr(),
            PIXEL_FORMAT_BGRA32,
            p.base.width * 4,
            0,
            0,
            p.base.width,
            p.base.height,
            p.base.xorMaskData,
            p.base.lengthXorMask,
            p.base.andMaskData,
            p.base.lengthAndMask,
            p.base.xorBpp,
            &(*(*ctx).gdi).palette,
        );
        if ok != 0 {
            p.pixels = Box::into_raw(Box::new(pixels));
        }
        ok
    }
}
unsafe extern "C" fn free_cursor(_: *mut Context, base: *mut Pointer) {
    unsafe {
        let p = &mut *base.cast::<Cursor>();
        if !p.pixels.is_null() {
            drop(Box::from_raw(p.pixels));
            p.pixels = ptr::null_mut();
        }
    }
}
unsafe extern "C" fn set(ctx: *mut Context, base: *mut Pointer) -> i32 {
    unsafe {
        let p = &*base.cast::<Cursor>();
        if !p.pixels.is_null() {
            Runtime::emit(
                runtime(ctx),
                J::obj([
                    ("event", "cursor".into()),
                    ("width", (p.base.width as i64).into()),
                    ("height", (p.base.height as i64).into()),
                    ("x", (p.base.xPos as i64).into()),
                    ("y", (p.base.yPos as i64).into()),
                ]),
                &*p.pixels,
            );
        }
        1
    }
}
unsafe extern "C" fn hide(ctx: *mut Context) -> i32 {
    unsafe {
        Runtime::event(runtime(ctx), "cursorShape", [("blank", true.into())]);
        1
    }
}
unsafe extern "C" fn default(ctx: *mut Context) -> i32 {
    unsafe {
        Runtime::event(runtime(ctx), "cursorShape", [("blank", false.into())]);
        1
    }
}
