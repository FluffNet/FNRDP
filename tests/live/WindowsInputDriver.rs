//! Interactive Windows test driver. Run in the logged-in desktop, never a service.
use std::{ffi::c_void, mem::size_of, ptr};
#[repr(C)]
#[derive(Clone, Copy)]
struct Mouse {
    x: i32,
    y: i32,
    data: u32,
    flags: u32,
    time: u32,
    extra: usize,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Key {
    vk: u16,
    scan: u16,
    flags: u32,
    time: u32,
    extra: usize,
}
#[repr(C)]
union Event {
    mouse: Mouse,
    key: Key,
}
#[repr(C)]
struct Input {
    kind: u32,
    event: Event,
}
#[link(name = "user32")]
unsafe extern "system" {
    fn SendInput(count: u32, inputs: *const Input, size: i32) -> u32;
    fn SetCursorPos(x: i32, y: i32) -> i32;
    fn FindWindowW(class: *const u16, title: *const u16) -> *mut c_void;
    fn SetForegroundWindow(window: *mut c_void) -> i32;
    fn MoveWindow(window: *mut c_void, x: i32, y: i32, width: i32, height: i32, repaint: i32) -> i32;
    fn GetOpenClipboardWindow() -> *mut c_void;
    fn GetClipboardOwner() -> *mut c_void;
    fn GetWindowThreadProcessId(window: *mut c_void, pid: *mut u32) -> u32;
    fn ShowWindow(window: *mut c_void, command: i32) -> i32;
    fn GetForegroundWindow() -> *mut c_void;
    fn AttachThreadInput(from: u32, to: u32, attach: i32) -> i32;
    fn EnumWindows(
        callback: unsafe extern "system" fn(*mut c_void, isize) -> i32,
        data: isize,
    ) -> i32;
    fn GetClassNameW(window: *mut c_void, text: *mut u16, count: i32) -> i32;
    fn GetWindowTextW(window: *mut c_void, text: *mut u16, count: i32) -> i32;
    fn IsWindowVisible(window: *mut c_void) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
    fn SwitchToThisWindow(window: *mut c_void, alt_tab: i32);
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}
fn send(input: Input) {
    assert_eq!(
        unsafe { SendInput(1, &input, size_of::<Input>() as i32) },
        1
    );
}
fn key(vk: u16, scan: u16, flags: u32) {
    send(Input {
        kind: 1,
        event: Event {
            key: Key {
                vk,
                scan,
                flags,
                time: 0,
                extra: 0,
            },
        },
    });
    std::thread::sleep(std::time::Duration::from_millis(60));
}
fn main() {
    let mut args = std::env::args().skip(1).collect::<Vec<_>>();
    if args[0] == "explorer-drag" {
        let name = args
            .remove(1)
            .encode_utf16()
            .chain(Some(0))
            .collect::<Vec<_>>();
        unsafe {
            let w = FindWindowW(ptr::null(), name.as_ptr());
            assert!(!w.is_null(), "Explorer source window not found");
            // Give this interactive test process ownership of the latest input
            // before requesting foreground activation (Windows focus policy).
            key(0x12, 0, 0);
            key(0x12, 0, 2);
            let thread = GetWindowThreadProcessId(GetForegroundWindow(), ptr::null_mut());
            let current = GetCurrentThreadId();
            let attached = AttachThreadInput(current, thread, 1);
            ShowWindow(w, 9);
            SwitchToThisWindow(w, 1);
            SetForegroundWindow(w);
            if attached != 0 {
                AttachThreadInput(current, thread, 0);
            }
            for _ in 0..20 {
                if GetForegroundWindow() == w {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            assert_eq!(
                GetForegroundWindow(),
                w,
                "Explorer did not receive foreground focus"
            );
        }
        args[0] = "screen-drag".into();
    }
    if args[0] == "windows" {
        unsafe extern "system" fn report(w: *mut c_void, _: isize) -> i32 {
            unsafe {
                let mut class = [0u16; 256];
                let n = GetClassNameW(w, class.as_mut_ptr(), 256);
                let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
                if class.contains("Tsc") || class.contains("FNRDP") {
                    let mut title = [0u16; 512];
                    let n = GetWindowTextW(w, title.as_mut_ptr(), 512);
                    let mut pid = 0;
                    GetWindowThreadProcessId(w, &mut pid);
                    println!(
                        "{w:?} pid={pid} visible={} class={class} title={}",
                        IsWindowVisible(w),
                        String::from_utf16_lossy(&title[..n.max(0) as usize])
                    );
                }
            }
            1
        }
        unsafe {
            EnumWindows(report, 0);
        }
        return;
    }
    if args[0] == "activate" || args[0] == "place" {
        let name = args[1].encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        unsafe {
            let w = FindWindowW(ptr::null(), name.as_ptr());
            assert!(!w.is_null(), "Test window not found");
            let thread = GetWindowThreadProcessId(GetForegroundWindow(), ptr::null_mut());
            let current = GetCurrentThreadId();
            let attached = AttachThreadInput(current, thread, 1);
            ShowWindow(w, 9);
            if args[0] == "place" {
                assert_eq!(args.len(), 6);
                assert_ne!(MoveWindow(w, args[2].parse().unwrap(), args[3].parse().unwrap(),
                    args[4].parse().unwrap(), args[5].parse().unwrap(), 1), 0);
            }
            SetForegroundWindow(w);
            if attached != 0 {
                AttachThreadInput(current, thread, 0);
            }
        }
        return;
    }
    if args[0] == "screen-click" {
        unsafe {
            SetCursorPos(args[1].parse().unwrap(), args[2].parse().unwrap());
        }
        for flags in [2, 4] {
            send(Input {
                kind: 0,
                event: Event {
                    mouse: Mouse {
                        x: 0,
                        y: 0,
                        data: 0,
                        flags,
                        time: 0,
                        extra: 0,
                    },
                },
            });
        }
        return;
    }
    let title = std::env::var("FNRDP_TEST_RDP_TITLE")
        .unwrap_or_else(|_| "host - 192.168.0.93 - Remote Desktop Connection".into())
        .encode_utf16()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let mut window = unsafe { FindWindowW(ptr::null(), title.as_ptr()) };
    if window.is_null() {
        let title = "192.168.0.93 - Remote Desktop Connection"
            .encode_utf16()
            .chain(Some(0))
            .collect::<Vec<_>>();
        window = unsafe { FindWindowW(ptr::null(), title.as_ptr()) };
    }
    assert!(
        !window.is_null() || matches!(args[0].as_str(), "screen-drag" | "screen-combo"),
        "Remote Desktop test window not found"
    );
    unsafe {
        if !matches!(args[0].as_str(), "screen-drag" | "screen-combo") {
            SetForegroundWindow(window);
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    match args[0].as_str() {
        "clipboard-state" => unsafe {
            for (name, w) in [
                ("open", GetOpenClipboardWindow()),
                ("owner", GetClipboardOwner()),
            ] {
                let mut pid = 0;
                GetWindowThreadProcessId(w, &mut pid);
                println!("{name}: pid={pid}, window={w:?}");
            }
        },
        "click" => {
            unsafe {
                SetCursorPos(args[1].parse().unwrap(), args[2].parse().unwrap());
            }
            for flags in [2, 4] {
                send(Input {
                    kind: 0,
                    event: Event {
                        mouse: Mouse {
                            x: 0,
                            y: 0,
                            data: 0,
                            flags,
                            time: 0,
                            extra: 0,
                        },
                    },
                });
            }
        }
        "drag" | "screen-drag" => {
            let p = args[1..]
                .iter()
                .map(|v| v.parse::<i32>().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(p.len(), 4);
            unsafe {
                SetCursorPos(p[0], p[1]);
            }
            send(Input {
                kind: 0,
                event: Event {
                    mouse: Mouse {
                        x: 0,
                        y: 0,
                        data: 0,
                        flags: 2,
                        time: 0,
                        extra: 0,
                    },
                },
            });
            for i in 1..=30 {
                let x = p[0] + (p[2] - p[0]) * i / 30;
                let y = p[1] + (p[3] - p[1]) * i / 30;
                send(Input {
                    kind: 0,
                    event: Event {
                        mouse: Mouse {
                            x: x * 65535 / unsafe { GetSystemMetrics(0) - 1 },
                            y: y * 65535 / unsafe { GetSystemMetrics(1) - 1 },
                            data: 0,
                            flags: 0x8001,
                            time: 0,
                            extra: 0,
                        },
                    },
                });
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
            send(Input {
                kind: 0,
                event: Event {
                    mouse: Mouse {
                        x: 0,
                        y: 0,
                        data: 0,
                        flags: 4,
                        time: 0,
                        extra: 0,
                    },
                },
            });
        }
        "text" | "text-stdin" => {
            let mut protected = String::new();
            let text = if args[0] == "text-stdin" {
                use std::io::Read;
                std::io::stdin().read_to_string(&mut protected).unwrap();
                protected.trim_end_matches(['\r', '\n'])
            } else { &args[1] };
            for code in text.encode_utf16() {
                key(0, code, 4);
                key(0, code, 6);
            }
        }
        "combo" | "screen-combo" => {
            let keys = args[1..]
                .iter()
                .map(|v| u16::from_str_radix(v, 16).unwrap())
                .collect::<Vec<_>>();
            for &vk in &keys {
                key(
                    vk,
                    0,
                    u32::from(matches!(
                        vk,
                        0xa3 | 0xa5 | 0x5b | 0x5c | 0x21..=0x28 | 0x2d | 0x2e
                    )),
                );
            }
            for &vk in keys.iter().rev() {
                key(
                    vk,
                    0,
                    2 | u32::from(matches!(
                        vk,
                        0xa3 | 0xa5 | 0x5b | 0x5c | 0x21..=0x28 | 0x2d | 0x2e
                    )),
                );
            }
        }
        _ => panic!("Expected click X Y, drag X1 Y1 X2 Y2, text TEXT, or combo HEX_VK ..."),
    }
}
