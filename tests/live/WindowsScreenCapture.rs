//! Disposable interactive desktop capture for VM integration evidence.
use std::{ffi::c_void, io::Write, ptr};
type Handle = *mut c_void;
#[repr(C)]
struct Header {
    size: u32, width: i32, height: i32, planes: u16, bits: u16,
    compression: u32, image_size: u32, xppm: i32, yppm: i32,
    used: u32, important: u32,
}
#[link(name = "user32")]
unsafe extern "system" {
    fn GetDC(window: Handle) -> Handle;
    fn ReleaseDC(window: Handle, dc: Handle) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
    fn SetProcessDPIAware() -> i32;
}
#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(dc: Handle) -> Handle;
    fn CreateCompatibleBitmap(dc: Handle, width: i32, height: i32) -> Handle;
    fn SelectObject(dc: Handle, object: Handle) -> Handle;
    fn BitBlt(dst: Handle, x: i32, y: i32, width: i32, height: i32,
        src: Handle, sx: i32, sy: i32, mode: u32) -> i32;
    fn GetDIBits(dc: Handle, bitmap: Handle, start: u32, lines: u32,
        data: *mut c_void, header: *mut Header, usage: u32) -> i32;
    fn DeleteObject(object: Handle) -> i32;
    fn DeleteDC(dc: Handle) -> i32;
}
fn main() {
    let path = std::env::args().nth(1).expect("Output BMP path");
    unsafe {
        SetProcessDPIAware();
        let (width, height) = (GetSystemMetrics(0), GetSystemMetrics(1));
        assert!(width > 0 && height > 0 && width <= 16384 && height <= 16384);
        let screen = GetDC(ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        assert!(!screen.is_null() && !dc.is_null() && !bitmap.is_null());
        let previous = SelectObject(dc, bitmap);
        assert_ne!(BitBlt(dc, 0, 0, width, height, screen, 0, 0, 0x40cc0020), 0);
        SelectObject(dc, previous);
        let bytes = (width as usize * 3 + 3) & !3;
        let mut pixels = vec![0u8; bytes * height as usize];
        let mut header = Header { size: 40, width, height, planes: 1, bits: 24,
            compression: 0, image_size: pixels.len() as u32, xppm: 0, yppm: 0,
            used: 0, important: 0 };
        assert_eq!(GetDIBits(screen, bitmap, 0, height as u32,
            pixels.as_mut_ptr().cast(), &mut header, 0), height);
        DeleteObject(bitmap);
        DeleteDC(dc);
        ReleaseDC(ptr::null_mut(), screen);
        let mut file = std::fs::File::create(path).unwrap();
        file.write_all(b"BM").unwrap();
        file.write_all(&(54u32 + pixels.len() as u32).to_le_bytes()).unwrap();
        file.write_all(&[0; 4]).unwrap();
        file.write_all(&54u32.to_le_bytes()).unwrap();
        let raw = std::slice::from_raw_parts((&header as *const Header).cast::<u8>(), 40);
        file.write_all(raw).unwrap();
        file.write_all(&pixels).unwrap();
        println!("Captured {width}x{height}");
    }
}
