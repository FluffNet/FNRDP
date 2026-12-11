//! Disposable Win32 pointer grid for live RDP fitting tests. No extra crates.
//! Build with rustc on Windows; pass an event-log path. Escape closes it.
use std::{ffi::c_void, fs::OpenOptions, io::Write, ptr, sync::OnceLock};
type Handle = *mut c_void;
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
#[repr(C)]
struct Class {
    style: u32,
    proc: Option<unsafe extern "system" fn(Handle, u32, usize, isize) -> isize>,
    class_extra: i32,
    window_extra: i32,
    instance: Handle,
    icon: Handle,
    cursor: Handle,
    background: Handle,
    menu: *const u16,
    name: *const u16,
}
#[repr(C)]
struct Message {
    window: Handle,
    message: u32,
    w: usize,
    l: isize,
    time: u32,
    x: i32,
    y: i32,
    private: u32,
}
#[repr(C)]
struct Paint {
    dc: Handle,
    erase: i32,
    rect: Rect,
    restore: i32,
    update: i32,
    reserved: [u8; 32],
}
#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassW(class: *const Class) -> u16;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        param: Handle,
    ) -> Handle;
    fn DefWindowProcW(window: Handle, message: u32, w: usize, l: isize) -> isize;
    fn GetMessageW(message: *mut Message, window: Handle, min: u32, max: u32) -> i32;
    fn TranslateMessage(message: *const Message) -> i32;
    fn DispatchMessageW(message: *const Message) -> isize;
    fn GetClientRect(window: Handle, rect: *mut Rect) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
    fn SetWindowPos(
        window: Handle,
        after: Handle,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        flags: u32,
    ) -> i32;
    fn InvalidateRect(window: Handle, rect: *const Rect, erase: i32) -> i32;
    fn BeginPaint(window: Handle, paint: *mut Paint) -> Handle;
    fn EndPaint(window: Handle, paint: *const Paint) -> i32;
    fn FillRect(dc: Handle, rect: *const Rect, brush: Handle) -> i32;
    fn FrameRect(dc: Handle, rect: *const Rect, brush: Handle) -> i32;
    fn DrawTextW(dc: Handle, text: *const u16, count: i32, rect: *mut Rect, flags: u32) -> i32;
    fn SetProcessDPIAware() -> i32;
    fn LoadCursorW(instance: Handle, name: *const u16) -> Handle;
    fn DestroyWindow(window: Handle) -> i32;
    fn PostQuitMessage(code: i32);
}
#[link(name = "gdi32")]
unsafe extern "system" {
    fn GetStockObject(index: i32) -> Handle;
    fn CreateFontW(
        height: i32,
        width: i32,
        angle: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike: u32,
        charset: u32,
        precision: u32,
        clip: u32,
        quality: u32,
        pitch: u32,
        face: *const u16,
    ) -> Handle;
    fn SelectObject(dc: Handle, object: Handle) -> Handle;
    fn DeleteObject(object: Handle) -> i32;
    fn SetBkMode(dc: Handle, mode: i32) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
}
static LOG: OnceLock<String> = OnceLock::new();
static mut CLICKS: [u32; 9] = [0; 9];
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}
fn log(text: &str) {
    if let Some(path) = LOG.get() {
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
            writeln!(file, "{text}").ok();
        }
    }
}
unsafe fn fit(window: Handle) {
    unsafe {
        SetWindowPos(
            window,
            ptr::null_mut(),
            GetSystemMetrics(76),
            GetSystemMetrics(77),
            GetSystemMetrics(78),
            GetSystemMetrics(79),
            0x44,
        );
    }
}
unsafe extern "system" fn event(window: Handle, message: u32, w: usize, l: isize) -> isize {
    unsafe {
        match message {
            0x7e | 0x2e0 => {
                fit(window);
                InvalidateRect(window, ptr::null(), 1);
                return 0;
            }
            5 => {
                let mut r = Rect::default();
                GetClientRect(window, &mut r);
                log(&format!(
                    "{{\"event\":\"size\",\"width\":{},\"height\":{}}}",
                    r.right, r.bottom
                ));
            }
            0x202 => {
                let mut r = Rect::default();
                GetClientRect(window, &mut r);
                let x = (l as u16) as i16 as i32;
                let y = ((l >> 16) as u16) as i16 as i32;
                if r.right > 0 && r.bottom > 0 && x >= 0 && y >= 0 && x < r.right && y < r.bottom {
                    let target = ((y * 3 / r.bottom) * 3 + x * 3 / r.right) as usize;
                    CLICKS[target] += 1;
                    log(&format!(
                        "{{\"event\":\"click\",\"target\":{target},\"x\":{x},\"y\":{y},\"width\":{},\"height\":{}}}",
                        r.right, r.bottom
                    ));
                    InvalidateRect(window, ptr::null(), 0);
                }
                return 0;
            }
            0x100 if w == 27 => {
                DestroyWindow(window);
                return 0;
            }
            2 => {
                PostQuitMessage(0);
                return 0;
            }
            15 => {
                let mut paint: Paint = std::mem::zeroed();
                let dc = BeginPaint(window, &mut paint);
                let mut r = Rect::default();
                GetClientRect(window, &mut r);
                let font = CreateFontW(
                    28,
                    0,
                    0,
                    0,
                    400,
                    0,
                    0,
                    0,
                    1,
                    0,
                    0,
                    5,
                    0,
                    wide("Segoe UI").as_ptr(),
                );
                let previous = SelectObject(dc, font);
                SetBkMode(dc, 1);
                for i in 0..9 {
                    let cell = Rect {
                        left: (i % 3) * r.right / 3,
                        top: (i / 3) * r.bottom / 3,
                        right: (i % 3 + 1) * r.right / 3,
                        bottom: (i / 3 + 1) * r.bottom / 3,
                    };
                    FillRect(dc, &cell, GetStockObject(0));
                    FrameRect(dc, &cell, GetStockObject(2));
                    let hits = CLICKS[i as usize];
                    for (line, text) in [
                        format!("Target {i}"),
                        format!("{} x {}", r.right, r.bottom),
                        format!("Clicks: {hits}"),
                    ]
                    .iter()
                    .enumerate()
                    {
                        let mid = (cell.top + cell.bottom) / 2;
                        let mut row = Rect {
                            top: mid - 48 + line as i32 * 32,
                            bottom: mid - 16 + line as i32 * 32,
                            ..cell
                        };
                        let text = wide(text);
                        DrawTextW(dc, text.as_ptr(), -1, &mut row, 0x25);
                    }
                }
                SelectObject(dc, previous);
                DeleteObject(font);
                EndPaint(window, &paint);
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(window, message, w, l)
    }
}
fn main() {
    LOG.set(std::env::args().nth(1).expect("Pass an event-log path"))
        .unwrap();
    unsafe {
        SetProcessDPIAware();
        let instance = GetModuleHandleW(ptr::null());
        let name = wide("FNRDPFullscreenPointerSink");
        let class = Class {
            style: 3,
            proc: Some(event),
            class_extra: 0,
            window_extra: 0,
            instance,
            icon: ptr::null_mut(),
            cursor: LoadCursorW(ptr::null_mut(), 32512usize as *const u16),
            background: GetStockObject(0),
            menu: ptr::null(),
            name: name.as_ptr(),
        };
        assert_ne!(RegisterClassW(&class), 0);
        let window = CreateWindowExW(
            0,
            name.as_ptr(),
            wide("FNRDP fullscreen pointer test").as_ptr(),
            0x90000000,
            GetSystemMetrics(76),
            GetSystemMetrics(77),
            GetSystemMetrics(78),
            GetSystemMetrics(79),
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null_mut(),
        );
        assert!(!window.is_null());
        let mut message: Message = std::mem::zeroed();
        loop {
            let result = GetMessageW(&mut message, ptr::null_mut(), 0, 0);
            assert!(result >= 0);
            if result == 0 {
                break;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}
