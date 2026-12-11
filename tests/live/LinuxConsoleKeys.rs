//! Disposable VM-console test input. Requires root and an explicitly named
//! evdev keyboard. Credentials arrive on stdin and are never logged.
use std::{
    fs::OpenOptions,
    io::{Read, Write},
    thread,
    time::Duration,
};
#[repr(C)]
struct Event {
    sec: isize,
    usec: isize,
    kind: u16,
    code: u16,
    value: i32,
}
fn event(file: &mut std::fs::File, kind: u16, code: u16, value: i32) {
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
}
fn tap(file: &mut std::fs::File, code: u16) {
    for value in [1, 0] {
        event(file, 1, code, value);
        event(file, 0, 0, 0);
        thread::sleep(Duration::from_millis(70));
    }
}
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    assert!(args.len() >= 2 && args[0].starts_with("/dev/input/event"));
    let mut file = OpenOptions::new().write(true).open(&args[0]).unwrap();
    match args[1].as_str() {
        "tap" => tap(&mut file, args[2].parse().unwrap()),
        "chord" => {
            let codes = args[2..].iter().map(|s| s.parse::<u16>().unwrap()).collect::<Vec<_>>();
            assert!((2..=4).contains(&codes.len()));
            for &code in &codes {
                event(&mut file, 1, code, 1);
                event(&mut file, 0, 0, 0);
                thread::sleep(Duration::from_millis(70));
            }
            for &code in codes.iter().rev() {
                event(&mut file, 1, code, 0);
                event(&mut file, 0, 0, 0);
                thread::sleep(Duration::from_millis(70));
            }
        }
        "type" => {
            let mut text = String::new();
            std::io::stdin().read_to_string(&mut text).unwrap();
            for c in text.bytes() {
                let code = match c {
                    b'1'..=b'9' => u16::from(c - b'1') + 2,
                    b'0' => 11,
                    b'\n' => 28,
                    b' ' => 57,
                    _ => {
                        const ROWS: [&[u8]; 3] = [b"qwertyuiop", b"asdfghjkl", b"zxcvbnm"];
                        ROWS.iter()
                            .zip([16, 30, 44])
                            .find_map(|(row, start)| {
                                row.iter().position(|v| *v == c).map(|i| start + i as u16)
                            })
                            .expect("ASCII console test input only")
                    }
                };
                tap(&mut file, code);
            }
            unsafe {
                for byte in text.as_bytes_mut() {
                    std::ptr::write_volatile(byte, 0);
                }
            }
        }
        _ => panic!("Expected DEVICE tap KEYCODE, DEVICE chord KEYCODES or DEVICE type < input"),
    }
    println!("Console test input delivered");
}
