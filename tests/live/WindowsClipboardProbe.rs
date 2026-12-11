//! Native clipboard QA, avoiding .NET's automatic format conversions.
//! Build with rustc on Windows and run in the interactive desktop.
use std::{ffi::c_void, ptr};
type Handle = *mut c_void;
#[repr(C)]
struct Format {
    id: u16,
    target: Handle,
    aspect: u32,
    index: i32,
    medium: u32,
}
#[repr(C)]
struct Medium {
    kind: u32,
    value: Handle,
    owner: Handle,
}
#[repr(C)]
struct Object {
    table: *const *const c_void,
}
#[link(name = "ole32")]
unsafe extern "system" {
    fn OleInitialize(reserved: Handle) -> i32;
    fn OleUninitialize();
    fn OleGetClipboard(object: *mut *mut Object) -> i32;
    fn ReleaseStgMedium(medium: *mut Medium);
}
#[link(name = "user32")]
unsafe extern "system" {
    fn OpenClipboard(window: Handle) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn RegisterClipboardFormatW(name: *const u16) -> u32;
    fn SetClipboardData(format: u32, memory: Handle) -> Handle;
    fn GetClipboardData(format: u32) -> Handle;
    fn EnumClipboardFormats(format: u32) -> u32;
    fn GetClipboardFormatNameW(format: u32, name: *mut u16, size: i32) -> i32;
    fn GetDesktopWindow() -> Handle;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalAlloc(flags: u32, size: usize) -> Handle;
    fn GlobalLock(memory: Handle) -> Handle;
    fn GlobalUnlock(memory: Handle) -> i32;
    fn GlobalSize(memory: Handle) -> usize;
}
fn format(name: &str) -> u32 {
    let wide = name.encode_utf16().chain([0]).collect::<Vec<_>>();
    unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
}
unsafe fn publish(id: u32, data: &[u8]) {
    unsafe {
        let memory = GlobalAlloc(2, data.len());
        assert!(!memory.is_null());
        let pointer = GlobalLock(memory);
        assert!(!pointer.is_null());
        ptr::copy_nonoverlapping(data.as_ptr(), pointer.cast(), data.len());
        GlobalUnlock(memory);
        assert!(!SetClipboardData(id, memory).is_null());
    }
}
unsafe fn release(object: *mut Object) {
    unsafe {
        let f: unsafe extern "system" fn(*mut Object) -> u32 =
            std::mem::transmute(*(*object).table.add(2));
        f(object);
    }
}
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    unsafe {
        assert!(OleInitialize(ptr::null_mut()) >= 0);
        match args[0].as_str() {
            "set-html" => {
                let mut html = std::fs::read(&args[1]).unwrap();
                html.push(0);
                let text = "FNRDP native HTML clipboard\0"
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<_>>();
                assert_ne!(OpenClipboard(GetDesktopWindow()), 0);
                assert_ne!(EmptyClipboard(), 0);
                publish(format("HTML Format"), &html);
                publish(13, &text);
                CloseClipboard();
                println!("Published native CF_HTML and Unicode text");
            }
            "formats" => {
                assert_ne!(OpenClipboard(ptr::null_mut()), 0);
                let mut id = EnumClipboardFormats(0);
                while id != 0 {
                    let mut name = [0u16; 256];
                    let n = GetClipboardFormatNameW(id, name.as_mut_ptr(), 256);
                    println!(
                        "{id}: {}",
                        String::from_utf16_lossy(&name[..n.max(0) as usize])
                    );
                    id = EnumClipboardFormats(id);
                }
                CloseClipboard();
            }
            "get-html" => {
                assert_ne!(OpenClipboard(ptr::null_mut()), 0);
                let memory = GetClipboardData(format("HTML Format"));
                assert!(!memory.is_null(), "Native HTML format missing");
                let n = GlobalSize(memory);
                assert!(n > 0 && n <= 1024 * 1024);
                let data = GlobalLock(memory);
                assert!(!data.is_null());
                std::fs::write(&args[1], std::slice::from_raw_parts(data.cast::<u8>(), n)).unwrap();
                GlobalUnlock(memory);
                CloseClipboard();
                println!("Saved {n} native CF_HTML bytes");
            }
            "file" => {
                let index: i32 = args[1].parse().unwrap();
                let mut object = ptr::null_mut();
                assert!(OleGetClipboard(&mut object) >= 0);
                let get: unsafe extern "system" fn(*mut Object, *const Format, *mut Medium) -> i32 =
                    std::mem::transmute(*(*object).table.add(3));
                let f = Format {
                    id: format("FileContents") as u16,
                    target: ptr::null_mut(),
                    aspect: 1,
                    index,
                    medium: 4,
                };
                let mut medium = Medium {
                    kind: 0,
                    value: ptr::null_mut(),
                    owner: ptr::null_mut(),
                };
                let result = get(object, &f, &mut medium);
                println!(
                    "FileContents[{index}] HRESULT={result:#x}, medium={}",
                    medium.kind
                );
                if result >= 0 && medium.kind == 4 {
                    let stream = medium.value.cast::<Object>();
                    let read: unsafe extern "system" fn(
                        *mut Object,
                        *mut u8,
                        u32,
                        *mut u32,
                    ) -> i32 = std::mem::transmute(*(*stream).table.add(3));
                    let mut data = Vec::new();
                    loop {
                        let mut bytes = [0u8; 65536];
                        let mut n = 0;
                        let hr = read(stream, bytes.as_mut_ptr(), bytes.len() as u32, &mut n);
                        println!("Read HRESULT={hr:#x}, bytes={n}");
                        assert!(hr >= 0 && n <= bytes.len() as u32);
                        data.extend_from_slice(&bytes[..n as usize]);
                        assert!(data.len() <= 1024 * 1024);
                        if n == 0 || hr == 1 {
                            break;
                        }
                    }
                    std::fs::write(&args[2], &data).unwrap();
                    println!("Saved {} bytes", data.len());
                }
                if result >= 0 {
                    ReleaseStgMedium(&mut medium);
                }
                release(object);
            }
            _ => panic!("Expected set-html FILE, get-html OUTPUT, formats, or file INDEX OUTPUT"),
        }
        OleUninitialize();
    }
}
