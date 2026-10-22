//! Standard MS-RDPEFS byte-range lock contention against ordinary mstsc.
use std::{
    fs::{self, OpenOptions},
    os::fd::AsRawFd,
    path::PathBuf,
    process::Command,
};
#[repr(C)]
struct Lock {
    kind: i16,
    whence: i16,
    start: i64,
    length: i64,
    pid: i32,
}
unsafe extern "C" {
    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
}
fn main() {
    let a = std::env::args().collect::<Vec<_>>();
    let child = a[1] == "child";
    let p = if child {
        PathBuf::from(&a[2])
    } else {
        PathBuf::from(&a[1]).join(format!("FNRDP-lock-{}.bin", std::process::id()))
    };
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(!child)
        .truncate(!child)
        .open(&p)
        .unwrap();
    let mut l = Lock {
        kind: 1,
        whence: 0,
        start: 5,
        length: 10,
        pid: 0,
    };
    let result = unsafe { fcntl(f.as_raw_fd(), 6, &mut l) };
    if child {
        if a[3] == "blocked" {
            assert_eq!(result, -1);
            assert!(matches!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(11 | 13)
            ));
        } else {
            assert_eq!(result, 0, "{}", std::io::Error::last_os_error());
        }
        return;
    }
    assert_eq!(result, 0, "{}", std::io::Error::last_os_error());
    let exe = std::env::current_exe().unwrap();
    assert!(
        Command::new(&exe)
            .args(["child", p.to_str().unwrap(), "blocked"])
            .status()
            .unwrap()
            .success()
    );
    l.kind = 2;
    assert_eq!(unsafe { fcntl(f.as_raw_fd(), 6, &mut l) }, 0);
    assert!(
        Command::new(exe)
            .args(["child", p.to_str().unwrap(), "free"])
            .status()
            .unwrap()
            .success()
    );
    drop(f);
    fs::remove_file(p).unwrap();
    println!("PASS standard Windows byte-range lock contention and unlock");
}
