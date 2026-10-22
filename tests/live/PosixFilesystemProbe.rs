//! Exercises native semantics on the mounted redirected filesystem, not mocks.
use std::{
    ffi::CString,
    fs::{self, OpenOptions},
    io::Write,
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, PermissionsExt, symlink},
        },
    },
    path::PathBuf,
};
#[repr(C)]
struct Times {
    sec: i64,
    ns: i64,
}
#[repr(C)]
struct Lock {
    kind: i16,
    whence: i16,
    start: i64,
    length: i64,
    pid: i32,
}
unsafe extern "C" {
    fn setxattr(p: *const i8, n: *const i8, v: *const u8, size: usize, flags: i32) -> i32;
    fn getxattr(p: *const i8, n: *const i8, v: *mut u8, size: usize) -> isize;
    fn removexattr(p: *const i8, n: *const i8) -> i32;
    fn chown(p: *const i8, u: u32, g: u32) -> i32;
    fn getuid() -> u32;
    fn getgid() -> u32;
    fn utimensat(dir: i32, p: *const i8, t: *const Times, flags: i32) -> i32;
    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
}
fn child(path: &str, blocked: bool) {
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    let mut l = Lock {
        kind: 1,
        whence: 0,
        start: 1,
        length: 10,
        pid: 0,
    };
    assert_eq!(
        unsafe { fcntl(f.as_raw_fd(), 5, &mut l) },
        0,
        "GETLK: {}",
        std::io::Error::last_os_error()
    );
    assert_eq!(l.kind != 2, blocked);
    l.kind = 1;
    let r = unsafe { fcntl(f.as_raw_fd(), 6, &mut l) };
    if blocked {
        assert_eq!(r, -1);
        assert!(matches!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(11 | 13)
        ));
    } else {
        assert_eq!(r, 0, "SETLK: {}", std::io::Error::last_os_error());
    }
}
fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    if args.get(1).is_some_and(|a| a == "lock-child") {
        child(&args[2], args[3] == "blocked");
        return;
    }
    let root = PathBuf::from(std::env::args().nth(1).unwrap())
        .join(format!("FNRDP-POSIX-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let path = root.join("native.bin");
    let mut f = OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    f.write_all(b"native filesystem").unwrap();
    f.sync_all().unwrap();
    println!("PASS durable fsync");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o750
    );
    println!("PASS full POSIX rwx mode");
    let hard = root.join("hard.bin");
    fs::hard_link(&path, &hard).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().ino(),
        fs::metadata(&hard).unwrap().ino()
    );
    assert_eq!(fs::metadata(&path).unwrap().nlink(), 2);
    println!("PASS hard link inode and link count");
    let soft = root.join("soft.bin");
    symlink("native.bin", &soft).unwrap();
    assert!(fs::symlink_metadata(&soft).unwrap().is_symlink());
    assert_eq!(fs::read_link(&soft).unwrap(), PathBuf::from("native.bin"));
    assert_eq!(fs::read(&soft).unwrap(), b"native filesystem");
    println!("PASS symlink, readlink and following links");
    let p = CString::new(path.as_os_str().as_bytes()).unwrap();
    let n = CString::new("user.fnrdp-test").unwrap();
    let data = b"binary\0attribute\xff";
    assert_eq!(
        unsafe { setxattr(p.as_ptr(), n.as_ptr(), data.as_ptr(), data.len(), 0) },
        0,
        "{}",
        std::io::Error::last_os_error()
    );
    let mut b = [0; 128];
    let size = unsafe { getxattr(p.as_ptr(), n.as_ptr(), b.as_mut_ptr(), b.len()) };
    assert_eq!(&b[..size as usize], data);
    assert_eq!(unsafe { removexattr(p.as_ptr(), n.as_ptr()) }, 0);
    println!("PASS binary extended attributes");
    assert_eq!(
        unsafe { chown(p.as_ptr(), getuid(), getgid()) },
        0,
        "{}",
        std::io::Error::last_os_error()
    );
    println!("PASS owner/group namespace mapping");
    let n = CString::new("system.posix_acl_access").unwrap();
    let mut acl = 2u32.to_le_bytes().to_vec();
    for (tag, perm, id) in [
        (1u16, 7u16, u32::MAX),
        (2, 4, 65534),
        (4, 0, u32::MAX),
        (16, 4, u32::MAX),
        (32, 0, u32::MAX),
    ] {
        acl.extend(tag.to_le_bytes());
        acl.extend(perm.to_le_bytes());
        acl.extend(id.to_le_bytes());
    }
    assert_eq!(
        unsafe { setxattr(p.as_ptr(), n.as_ptr(), acl.as_ptr(), acl.len(), 0) },
        0,
        "ACL: {}",
        std::io::Error::last_os_error()
    );
    let mut b = [0; 128];
    let size = unsafe { getxattr(p.as_ptr(), n.as_ptr(), b.as_mut_ptr(), b.len()) };
    assert!(size >= 0);
    assert_eq!(&b[..size as usize], &acl);
    assert_eq!(unsafe { removexattr(p.as_ptr(), n.as_ptr()) }, 0);
    println!("PASS POSIX ACL storage round trip");
    let times = [
        Times {
            sec: 1700000000,
            ns: 123456789,
        },
        Times {
            sec: 1700000001,
            ns: 987654321,
        },
    ];
    assert_eq!(
        unsafe { utimensat(-100, p.as_ptr(), times.as_ptr(), 0) },
        0,
        "times: {}",
        std::io::Error::last_os_error()
    );
    assert_eq!(fs::metadata(&path).unwrap().mtime_nsec(), 987654321);
    println!("PASS nanosecond timestamps");
    let mut l = Lock {
        kind: 1,
        whence: 0,
        start: 1,
        length: 10,
        pid: 0,
    };
    assert_eq!(
        unsafe { fcntl(f.as_raw_fd(), 6, &mut l) },
        0,
        "SETLK: {}",
        std::io::Error::last_os_error()
    );
    let exe = std::env::current_exe().unwrap();
    assert!(
        std::process::Command::new(&exe)
            .args(["lock-child", path.to_str().unwrap(), "blocked"])
            .status()
            .unwrap()
            .success()
    );
    l.kind = 2;
    assert_eq!(unsafe { fcntl(f.as_raw_fd(), 6, &mut l) }, 0);
    assert!(
        std::process::Command::new(exe)
            .args(["lock-child", path.to_str().unwrap(), "free"])
            .status()
            .unwrap()
            .success()
    );
    println!("PASS cross-process byte-range lock contention and unlock");
    drop(f);
    fs::remove_file(&soft).unwrap();
    fs::remove_file(&hard).unwrap();
    fs::remove_file(&path).unwrap();
    fs::remove_dir(root).unwrap();
    println!("PASS native cleanup");
}
