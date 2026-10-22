use std::{
    fs::{File, OpenOptions},
    io::Write,
    os::fd::AsRawFd,
    thread,
    time::Duration,
};
unsafe extern "C" {
    fn ioctl(fd: i32, request: usize, ...) -> i32;
}
#[repr(C)]
struct Setup {
    bus: u16,
    vendor: u16,
    product: u16,
    version: u16,
    name: [u8; 80],
    effects: u32,
}
#[repr(C)]
struct Event {
    sec: isize,
    usec: isize,
    kind: u16,
    code: u16,
    value: i32,
}
fn event(file: &mut File, kind: u16, code: u16, value: i32) {
    let e = Event {
        sec: 0,
        usec: 0,
        kind,
        code,
        value,
    };
    unsafe {
        file.write_all(std::slice::from_raw_parts(
            (&e as *const Event).cast(),
            std::mem::size_of::<Event>(),
        ))
        .unwrap();
    }
    let sync = Event {
        sec: 0,
        usec: 0,
        kind: 0,
        code: 0,
        value: 0,
    };
    unsafe {
        file.write_all(std::slice::from_raw_parts(
            (&sync as *const Event).cast(),
            std::mem::size_of::<Event>(),
        ))
        .unwrap();
    }
    thread::sleep(Duration::from_millis(30));
}
fn main() {
    let mut file = OpenOptions::new().write(true).open("/dev/uinput").unwrap();
    let fd = file.as_raw_fd();
    unsafe {
        for kind in [1, 2] {
            assert_eq!(ioctl(fd, 0x40045564, kind as i32), 0);
        }
        for code in (1..=127).chain([0x110, 0x113, 0x114]) {
            assert_eq!(ioctl(fd, 0x40045565, code as i32), 0);
        }
        for axis in [0, 1] {
            assert_eq!(ioctl(fd, 0x40045566, axis as i32), 0);
        }
        let mut setup = Setup {
            bus: 3,
            vendor: 0x1209,
            product: 0x4652,
            version: 1,
            name: [0; 80],
            effects: 0,
        };
        let name = b"FNRDP authorized keyboard test";
        setup.name[..name.len()].copy_from_slice(name);
        assert_eq!(ioctl(fd, 0x405c5503, &setup), 0);
        assert_eq!(ioctl(fd, 0x5501), 0);
    }
    thread::sleep(Duration::from_millis(500));
    for argument in std::env::args().skip(1) {
        match Some(argument.as_str()) {
            Some("focus") => {
                for (axis, value) in [(0, -10000), (1, -10000), (0, 300), (1, 300)] {
                    event(&mut file, 2, axis, value);
                }
                event(&mut file, 1, 0x110, 1);
                event(&mut file, 1, 0x110, 0);
            }
            Some("alt-tab") => {
                for (code, value) in [(56, 1), (15, 1), (15, 0), (56, 0)] {
                    event(&mut file, 1, code, value);
                }
            }
            Some("meta") => {
                event(&mut file, 1, 125, 1);
                event(&mut file, 1, 125, 0);
            }
            Some("escape") => {
                event(&mut file, 1, 1, 1);
                event(&mut file, 1, 1, 0);
            }
            Some("back" | "forward") => {
                let code = if argument == "back" { 0x113 } else { 0x114 };
                event(&mut file, 1, code, 1);
                event(&mut file, 1, code, 0);
            }
            Some(name) => {
                let keys: &[u16] = match name {
                    "alt-f4" => &[56, 62],
                    "alt-shift-tab" => &[56, 42, 15],
                    "ctrl-tab" => &[29, 15],
                    "ctrl-shift-tab" => &[29, 42, 15],
                    "ctrl-a" => &[29, 30],
                    "ctrl-c" => &[29, 46],
                    "ctrl-v" => &[29, 47],
                    "ctrl-x" => &[29, 45],
                    "ctrl-z" => &[29, 44],
                    "ctrl-y" => &[29, 21],
                    "ctrl-s" => &[29, 31],
                    "ctrl-f" => &[29, 33],
                    "ctrl-w" => &[29, 17],
                    "ctrl-q" => &[29, 16],
                    "ctrl-shift-escape" => &[29, 42, 1],
                    "ctrl-alt-enter" => &[29, 56, 28],
                    "ctrl-alt-home" => &[29, 56, 102],
                    "ctrl-alt-end" => &[29, 56, 107],
                    "ctrl-alt-del" => &[29, 56, 111],
                    "shift-tab" => &[42, 15],
                    "win-r" => &[125, 19],
                    "enter" => &[28],
                    "numpad-enter" => &[96],
                    "win-e" => &[125, 18],
                    "win-d" => &[125, 32],
                    "win-l" => &[125, 38],
                    "alt-space" => &[56, 57],
                    "alt-enter" => &[56, 28],
                    _ => panic!("Unknown test combination"),
                };
                for code in keys {
                    event(&mut file, 1, *code, 1);
                }
                for code in keys.iter().rev() {
                    event(&mut file, 1, *code, 0);
                }
            }
            None => panic!("A named keyboard test is required"),
        }
        println!("Delivered native test: {argument}");
        thread::sleep(Duration::from_millis(150));
    }
    thread::sleep(Duration::from_millis(200));
    unsafe {
        ioctl(fd, 0x5502);
    }
}
