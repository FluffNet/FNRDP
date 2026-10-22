//! Optional root-only test source on the client: a temporary relative mouse.
//! Emits motion only, never clicks or keys. Dropping the fd destroys the device.
use std::{
    fs::OpenOptions,
    io::{self, Write},
    os::fd::AsRawFd,
    thread,
    time::Duration,
};
#[repr(C)]
struct Setup {
    id: [u16; 4],
    name: [u8; 80],
    effects: u32,
}
#[repr(C)]
struct Event {
    seconds: isize,
    micros: isize,
    kind: u16,
    code: u16,
    value: i32,
}
unsafe extern "C" {
    fn ioctl(fd: i32, request: usize, ...) -> i32;
}
fn checked(value: i32) -> io::Result<()> {
    if value < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn emit(file: &mut std::fs::File, kind: u16, code: u16, value: i32) -> io::Result<()> {
    let event = Event {
        seconds: 0,
        micros: 0,
        kind,
        code,
        value,
    };
    file.write_all(unsafe {
        std::slice::from_raw_parts(
            (&event as *const Event).cast(),
            std::mem::size_of::<Event>(),
        )
    })
}
struct Device(std::fs::File);
impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            ioctl(self.0.as_raw_fd(), 0x5502usize);
        }
    }
}
fn main() -> io::Result<()> {
    let file = OpenOptions::new().write(true).open("/dev/uinput")?;
    let fd = file.as_raw_fd();
    unsafe {
        checked(ioctl(fd, 0x40045564usize, 1i32))?;
        checked(ioctl(fd, 0x40045564usize, 2i32))?;
        checked(ioctl(fd, 0x40045565usize, 0x110i32))?;
        checked(ioctl(fd, 0x40045566usize, 0i32))?;
        checked(ioctl(fd, 0x40045566usize, 1i32))?;
    }
    let mut setup = Setup {
        id: [6, 0x1234, 0x5678, 1],
        name: [0; 80],
        effects: 0,
    };
    let name = b"FNRDP Mouse Lab synthetic motion";
    setup.name[..name.len()].copy_from_slice(name);
    unsafe {
        checked(ioctl(fd, 0x405c5503usize, &setup as *const Setup))?;
        checked(ioctl(fd, 0x5501usize))?;
    }
    let mut device = Device(file);
    thread::sleep(Duration::from_secs(1));
    for _ in 0..120 {
        emit(&mut device.0, 2, 0, 3)?;
        emit(&mut device.0, 2, 1, -1)?;
        emit(&mut device.0, 0, 0, 0)?;
        thread::sleep(Duration::from_millis(8));
    }
    println!("Delivered 120 native motion reports: dx=360 dy=-120; no buttons or keys");
    Ok(())
}
