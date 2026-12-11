//! Unprivileged user-session FUSE helper. The network host retains its existing
//! NoNewPrivileges sandbox; the user's ordinary system FUSE mount helper opens
//! the filesystem. A private same-UID socket carries bounded file operations.
use super::*;
use std::{ffi::CStr, sync::atomic::AtomicUsize};
static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn stop(_: i32) {
    STOP.store(true, Ordering::Release);
}
unsafe extern "C" {
    fn fuse_new_31(
        args: *mut HostFuseArgs,
        ops: *const HostFuseOperations,
        size: usize,
        data: *mut c_void,
    ) -> *mut c_void;
    fn fuse_mount(fuse: *mut c_void, path: *const c_char) -> i32;
    fn fuse_unmount(fuse: *mut c_void);
    fn fuse_destroy(fuse: *mut c_void);
    fn fuse_exit(fuse: *mut c_void);
    fn fuse_loop_mt_31(fuse: *mut c_void, clone_fd: i32) -> i32;
    fn fuse_get_context() -> *mut HostFuseContext;
    fn fuse_opt_free_args(args: *mut HostFuseArgs);
    fn getgid() -> u32;
}
struct Client {
    socket: Mutex<UnixStream>,
    failed: AtomicBool,
    directories: Mutex<BTreeMap<String, (Instant, J)>>,
}
impl Client {
    fn call(&self, request: J) -> Result<J, i32> {
        if self.failed.load(Ordering::Acquire) {
            return Err(107);
        }
        let listing = request["op"].str() == "list";
        let path = request["path"].str();
        if listing {
            if let Some((time, rows)) = self.directories.lock().map_err(|_| 5)?.get(path) {
                if time.elapsed() < Duration::from_secs(2) {
                    return Ok(rows.clone());
                }
            }
        }
        let mut socket = self.socket.lock().map_err(|_| 5)?;
        let response = send(&mut socket, &request).and_then(|()| receive(&mut socket));
        match response {
            Ok(reply) if reply["error"].int() == 0 => {
                let value = reply["value"].clone();
                let mut cache = self.directories.lock().map_err(|_| 5)?;
                if listing {
                    // getattr for every child must not enumerate the same
                    // remote directory again. Keep at most sixteen bounded
                    // replies; expire quickly for changes made on the client.
                    cache.retain(|_, (time, _)| time.elapsed() < Duration::from_secs(2));
                    if cache.len() >= 16 {
                        if let Some(oldest) = cache
                            .iter()
                            .min_by_key(|(_, (time, _))| *time)
                            .map(|(path, _)| path.clone())
                        {
                            cache.remove(&oldest);
                        }
                    }
                    cache.insert(path.to_owned(), (Instant::now(), value.clone()));
                } else if !matches!(request["op"].str(), "ping" | "read" | "close") {
                    cache.clear();
                }
                Ok(value)
            }
            Ok(reply) => Err(reply["error"].int().clamp(1, 4095) as i32),
            Err(_) => {
                self.failed.store(true, Ordering::Release);
                Err(107)
            }
        }
    }
}
unsafe fn client<'a>() -> &'a Client {
    unsafe { &*(*fuse_get_context()).private_data.cast::<Client>() }
}
unsafe fn name(path: *const c_char) -> Result<String, i32> {
    if path.is_null() {
        return Err(22);
    }
    unsafe { CStr::from_ptr(path) }
        .to_str()
        .map(str::to_owned)
        .map_err(|_| 84)
}
fn request(op: &str, path: &str) -> J {
    J::obj([("op", op.into()), ("path", path.into())])
}
fn details(c: &Client, path: &str) -> Result<J, i32> {
    if path == "/" {
        return Ok(entry("", 0, true, 0));
    }
    if path[1..].contains('/') {
        return c.call(request("stat", path));
    }
    let rows = c.call(request("list", "/"))?;
    rows.arr()
        .iter()
        .find(|e| e["name"].str() == &path[1..])
        .cloned()
        .ok_or(2)
}
fn stat(value: &J) -> HostStat {
    let mut s: HostStat = zero();
    s.st_mode = if value["directory"].bool() {
        0o40700
    } else {
        0o100600
    };
    s.st_nlink = if value["directory"].bool() { 2 } else { 1 };
    s.st_uid = super::super::auth::uid();
    s.st_gid = unsafe { getgid() };
    s.st_size = value["size"].int();
    s.st_blksize = BLOCK as _;
    s.st_blocks = (s.st_size + 511) / 512;
    s.st_mtim.tv_sec = value["mtime"].int();
    s.st_atim.tv_sec = value["atime"].int();
    s.st_ctim = s.st_mtim;
    if value.has("mode") {
        let number = |key: &str| {
            value[key]
                .str()
                .parse::<u64>()
                .unwrap_or(value[key].int() as u64)
        };
        s.st_mode = value["mode"].int() as u32;
        s.st_size = number("size") as i64;
        s.st_ino = number("inode");
        s.st_nlink = number("nlink").try_into().unwrap_or(s.st_nlink);
        if !value["owner"].bool() {
            s.st_uid = value["uid"].int() as u32;
        }
        if !value["own_group"].bool() {
            s.st_gid = value["gid"].int() as u32;
        }
        s.st_mtim.tv_nsec = value["mtime_ns"].int();
        s.st_atim.tv_nsec = value["atime_ns"].int();
        s.st_ctim.tv_sec = value["ctime"].int();
        s.st_ctim.tv_nsec = value["ctime_ns"].int();
    }
    if value["readonly"].bool() {
        s.st_mode &= !0o200;
    }
    s
}
unsafe extern "C" fn readlink(path: *const c_char, buffer: *mut c_char, size: usize) -> i32 {
    if buffer.is_null() || size == 0 {
        return -22;
    }
    let value = unsafe { name(path).and_then(|p| client().call(request("readlink", &p))) };
    match value {
        Ok(v) => {
            let b = v.str().as_bytes();
            if b.len() >= size {
                return -36;
            }
            unsafe {
                ptr::copy_nonoverlapping(b.as_ptr(), buffer.cast(), b.len());
                *buffer.add(b.len()) = 0;
            }
            0
        }
        Err(e) => -e,
    }
}
unsafe extern "C" fn symlink(target: *const c_char, path: *const c_char) -> i32 {
    unsafe {
        name(target).and_then(|target| {
            name(path).and_then(|p| {
                client().call(J::obj([
                    ("op", "symlink".into()),
                    ("path", p.into()),
                    ("target", target.into()),
                ]))
            })
        })
    }
    .map(|_| 0)
    .unwrap_or_else(|e| -e)
}
unsafe extern "C" fn link(old: *const c_char, path: *const c_char) -> i32 {
    unsafe {
        name(old).and_then(|old| {
            name(path).and_then(|p| {
                client().call(J::obj([
                    ("op", "link".into()),
                    ("path", p.into()),
                    ("oldpath", old.into()),
                ]))
            })
        })
    }
    .map(|_| 0)
    .unwrap_or_else(|e| -e)
}
unsafe extern "C" fn chown(path: *const c_char, uid: u32, gid: u32, _: *mut HostFuseFile) -> i32 {
    unsafe {
        name(path).and_then(|p| {
            client().call(J::obj([
                ("op", "chown".into()),
                ("path", p.into()),
                (
                    "uid",
                    if uid == u32::MAX { -1i64 } else { uid as i64 }.into(),
                ),
                (
                    "gid",
                    if gid == u32::MAX { -1i64 } else { gid as i64 }.into(),
                ),
                ("own_uid", (uid == super::super::auth::uid()).into()),
                ("own_gid", (gid == getgid()).into()),
            ]))
        })
    }
    .map(|_| 0)
    .unwrap_or_else(|e| -e)
}
unsafe fn xattr(path: *const c_char, key: *const c_char, op: &str) -> Result<J, i32> {
    unsafe {
        name(path).and_then(|p| {
            let key = if key.is_null() {
                String::new()
            } else {
                name(key)?
            };
            Ok(J::obj([
                ("op", op.into()),
                ("path", p.into()),
                ("name", key.into()),
            ]))
        })
    }
}
unsafe extern "C" fn setxattr(
    path: *const c_char,
    key: *const c_char,
    data: *const c_char,
    size: usize,
    flags: i32,
) -> i32 {
    if size > 65536 || size > 0 && data.is_null() {
        return -22;
    }
    unsafe {
        xattr(path, key, "setxattr").and_then(|mut r| {
            if let J::Object(ref mut m) = r {
                m.insert(
                    "data".into(),
                    crate::rdp::drive::posix::hex(if size == 0 {
                        &[]
                    } else {
                        std::slice::from_raw_parts(data.cast(), size)
                    })
                    .into(),
                );
                m.insert("flags".into(), (flags as i64).into());
            }
            client().call(r)
        })
    }
    .map(|_| 0)
    .unwrap_or_else(|e| -e)
}
unsafe fn xattr_read(
    path: *const c_char,
    key: *const c_char,
    out: *mut c_char,
    size: usize,
    op: &str,
) -> i32 {
    let result = unsafe {
        xattr(path, key, op)
            .and_then(|r| client().call(r))
            .and_then(|v| crate::rdp::drive::posix::unhex(v.str()))
    };
    match result {
        Err(e) => -e,
        Ok(b) => {
            if size == 0 {
                return b.len() as i32;
            }
            if size < b.len() {
                return -34;
            }
            if out.is_null() {
                return -22;
            }
            unsafe {
                ptr::copy_nonoverlapping(b.as_ptr(), out.cast(), b.len());
            }
            b.len() as i32
        }
    }
}
unsafe extern "C" fn getxattr(p: *const c_char, k: *const c_char, b: *mut c_char, n: usize) -> i32 {
    unsafe { xattr_read(p, k, b, n, "getxattr") }
}
unsafe extern "C" fn listxattr(p: *const c_char, b: *mut c_char, n: usize) -> i32 {
    unsafe { xattr_read(p, ptr::null(), b, n, "listxattr") }
}
unsafe extern "C" fn removexattr(p: *const c_char, k: *const c_char) -> i32 {
    unsafe { xattr(p, k, "removexattr").and_then(|r| client().call(r)) }
        .map(|_| 0)
        .unwrap_or_else(|e| -e)
}
unsafe extern "C" fn lock(
    path: *const c_char,
    file: *mut HostFuseFile,
    cmd: i32,
    value: *mut HostFlock,
) -> i32 {
    if file.is_null() || value.is_null() || ![5, 6, 7].contains(&cmd) {
        return -22;
    }
    let result = unsafe {
        name(path).and_then(|p| {
            loop {
                let lock = &*value;
                let reply = client().call(J::obj([
                    ("op", "lock".into()),
                    ("path", p.as_str().into()),
                    ("file", ((*file).fh as i64).into()),
                    ("owner", (*file).lock_owner.to_string().into()),
                    ("query", (cmd == 5).into()),
                    ("type", (lock.l_type as i64).into()),
                    ("whence", (lock.l_whence as i64).into()),
                    ("start", lock.l_start.to_string().into()),
                    ("length", lock.l_len.to_string().into()),
                ]));
                match reply {
                    Err(11 | 13) if cmd == 7 => {
                        if STOP.load(Ordering::Acquire) {
                            return Err(4);
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    Err(e) => return Err(e),
                    Ok(r) => {
                        if cmd == 5 {
                            (*value).l_type = r["type"].int() as i16;
                            (*value).l_start = r["start"].str().parse().map_err(|_| 5)?;
                            (*value).l_len = r["length"].str().parse().map_err(|_| 5)?;
                            (*value).l_pid = r["pid"].int() as i32;
                        }
                        return Ok(());
                    }
                }
            }
        })
    };
    result.map(|_| 0).unwrap_or_else(|e| -e)
}
unsafe extern "C" fn getattr(path: *const c_char, out: *mut HostStat, _: *mut HostFuseFile) -> i32 {
    let result = unsafe { name(path).and_then(|p| details(client(), &p)) };
    match result {
        Ok(v) if !out.is_null() => {
            unsafe { ptr::write(out, stat(&v)) };
            0
        }
        Ok(_) => -22,
        Err(e) => -e,
    }
}
type Filler =
    Option<unsafe extern "C" fn(*mut c_void, *const c_char, *const HostStat, i64, u32) -> i32>;
unsafe extern "C" fn readdir(
    path: *const c_char,
    buffer: *mut c_void,
    fill: Filler,
    offset: i64,
    _: *mut HostFuseFile,
    _: u32,
) -> i32 {
    let Some(fill) = fill else { return -22 };
    let result = unsafe { name(path).and_then(|p| client().call(request("list", &p))) };
    match result {
        Err(e) => -e,
        Ok(rows) => {
            let mut entries = vec![entry(".", 0, true, 0), entry("..", 0, true, 0)];
            entries.extend_from_slice(rows.arr());
            for (i, value) in entries.iter().enumerate().skip(offset.max(0) as usize) {
                let Ok(name) = CString::new(value["name"].str()) else {
                    continue;
                };
                let s = stat(value);
                if unsafe { fill(buffer, name.as_ptr(), &s, (i + 1) as i64, 0) } != 0 {
                    break;
                }
            }
            0
        }
    }
}
unsafe fn do_open(path: *const c_char, file: *mut HostFuseFile, create: bool, mode: u32) -> i32 {
    if file.is_null() {
        return -22;
    }
    let result = unsafe {
        name(path).and_then(|p| {
            let flags = (*file).flags;
            let write = flags & 3 != 0;
            let disposition = if flags & 0x200 != 0 {
                5
            } else if create {
                if flags & 0x80 != 0 { 2 } else { 3 }
            } else {
                1
            };
            let opened = client().call(J::obj([
                ("op", "open".into()),
                ("path", p.as_str().into()),
                ("write", write.into()),
                ("disposition", disposition.into()),
            ]))?;
            if create {
                if let Err(e) = client().call(J::obj([
                    ("op", "chmod".into()),
                    ("path", p.as_str().into()),
                    ("mode", (mode as i64).into()),
                ])) {
                    let _ = client().call(J::obj([
                        ("op", "close".into()),
                        ("path", p.as_str().into()),
                        ("file", opened["file"].clone()),
                    ]));
                    return Err(e);
                }
            }
            Ok(opened)
        })
    };
    match result {
        Ok(value) => {
            unsafe { (*file).fh = value["file"].int() as u64 };
            0
        }
        Err(e) => -e,
    }
}
unsafe extern "C" fn open(path: *const c_char, file: *mut HostFuseFile) -> i32 {
    unsafe { do_open(path, file, false, 0) }
}
unsafe extern "C" fn create(path: *const c_char, mode: u32, file: *mut HostFuseFile) -> i32 {
    unsafe { do_open(path, file, true, mode) }
}
unsafe extern "C" fn read(
    path: *const c_char,
    out: *mut c_char,
    size: usize,
    offset: i64,
    file: *mut HostFuseFile,
) -> i32 {
    if file.is_null() || out.is_null() || size > 1024 * 1024 || offset < 0 {
        return -22;
    }
    let result = unsafe {
        name(path).and_then(|p| {
            let mut total = 0;
            while total < size {
                let length = (size - total).min(BLOCK);
                let value = client().call(J::obj([
                    ("op", "read".into()),
                    ("path", p.as_str().into()),
                    ("file", ((*file).fh as i64).into()),
                    ("length", length.into()),
                    ("offset", offset.saturating_add(total as i64).into()),
                ]))?;
                let bytes = unhex(value.str()).ok_or(5)?;
                if bytes.len() > length {
                    return Err(5);
                }
                ptr::copy_nonoverlapping(bytes.as_ptr(), out.add(total).cast(), bytes.len());
                total += bytes.len();
                if bytes.len() < length {
                    break;
                }
            }
            Ok(total as i32)
        })
    };
    result.unwrap_or_else(|e| -e)
}
unsafe extern "C" fn write(
    path: *const c_char,
    bytes: *const c_char,
    size: usize,
    offset: i64,
    file: *mut HostFuseFile,
) -> i32 {
    if file.is_null() || bytes.is_null() || size > 1024 * 1024 || offset < 0 {
        return -22;
    }
    let result = unsafe {
        name(path).and_then(|p| {
            let mut total = 0;
            while total < size {
                let length = (size - total).min(BLOCK);
                let data = hex(std::slice::from_raw_parts(bytes.add(total).cast(), length));
                let value = client().call(J::obj([
                    ("op", "write".into()),
                    ("path", p.as_str().into()),
                    ("file", ((*file).fh as i64).into()),
                    ("data", data.into()),
                    ("offset", offset.saturating_add(total as i64).into()),
                ]))?;
                let n = usize::try_from(value.int()).map_err(|_| 5)?;
                if n > length || n == 0 {
                    return Err(5);
                }
                total += n;
            }
            Ok(total as i32)
        })
    };
    result.unwrap_or_else(|e| -e)
}
unsafe extern "C" fn release(path: *const c_char, file: *mut HostFuseFile) -> i32 {
    if file.is_null() {
        return -22;
    }
    unsafe {
        name(path).and_then(|p| {
            client().call(J::obj([
                ("op", "close".into()),
                ("path", p.into()),
                ("file", ((*file).fh as i64).into()),
            ]))
        })
    }
    .map(|_| 0)
    .unwrap_or_else(|e| -e)
}
unsafe fn simple(op: &str, path: *const c_char) -> i32 {
    unsafe { name(path).and_then(|p| client().call(request(op, &p))) }
        .map(|_| 0)
        .unwrap_or_else(|e| -e)
}
unsafe extern "C" fn mkdir(path: *const c_char, mode: u32) -> i32 {
    let r = unsafe { simple("mkdir", path) };
    if r != 0 {
        return r;
    }
    unsafe { chmod(path, mode, ptr::null_mut()) }
}
unsafe extern "C" fn unlink(path: *const c_char) -> i32 {
    unsafe { simple("unlink", path) }
}
unsafe extern "C" fn rmdir(path: *const c_char) -> i32 {
    unsafe { simple("rmdir", path) }
}
unsafe extern "C" fn rename(old: *const c_char, new: *const c_char, flags: u32) -> i32 {
    if flags & !1 != 0 {
        return -95;
    }
    unsafe {
        name(old).and_then(|old| {
            name(new).and_then(|new| {
                client().call(J::obj([
                    ("op", "rename".into()),
                    ("path", old.into()),
                    ("newpath", new.into()),
                    ("replace", (flags & 1 == 0).into()),
                ]))
            })
        })
    }
    .map(|_| 0)
    .unwrap_or_else(|e| -e)
}
unsafe extern "C" fn truncate(path: *const c_char, size: i64, _: *mut HostFuseFile) -> i32 {
    if size < 0 {
        return -22;
    }
    unsafe {
        name(path).and_then(|p| {
            client().call(J::obj([
                ("op", "truncate".into()),
                ("path", p.into()),
                ("size", size.into()),
            ]))
        })
    }
    .map(|_| 0)
    .unwrap_or_else(|e| -e)
}
unsafe extern "C" fn chmod(path: *const c_char, mode: u32, _: *mut HostFuseFile) -> i32 {
    unsafe {
        name(path).and_then(|p| {
            client().call(J::obj([
                ("op", "chmod".into()),
                ("path", p.into()),
                ("mode", (mode as i64).into()),
            ]))
        })
    }
    .map(|_| 0)
    .unwrap_or_else(|e| -e)
}
unsafe extern "C" fn utimens(
    path: *const c_char,
    times: *const HostTimespec,
    _: *mut HostFuseFile,
) -> i32 {
    if times.is_null() {
        return -22;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|t| t.as_secs() as i64)
        .unwrap_or(0);
    let value = |t: &HostTimespec| {
        if t.tv_nsec == 1073741822 {
            -1
        } else if t.tv_nsec == 1073741823 {
            now
        } else {
            t.tv_sec
        }
    };
    unsafe {
        name(path).and_then(|p| {
            client().call(J::obj([
                ("op", "times".into()),
                ("path", p.into()),
                ("atime", value(&*times).into()),
                ("mtime", value(&*times.add(1)).into()),
                ("atime_ns", (*times).tv_nsec.into()),
                ("mtime_ns", (*times.add(1)).tv_nsec.into()),
            ]))
        })
    }
    .map(|_| 0)
    .unwrap_or_else(|e| -e)
}
unsafe extern "C" fn statfs(path: *const c_char, out: *mut HostStatVfs) -> i32 {
    if out.is_null() {
        return -22;
    }
    let result = unsafe { name(path).and_then(|p| client().call(request("statfs", &p))) };
    match result {
        Ok(v) => {
            let mut stat: HostStatVfs = zero();
            stat.f_bsize = 4096;
            stat.f_frsize = 4096;
            stat.f_blocks = v["total"].int().max(0) as u64 / 4096;
            stat.f_bfree = v["free"].int().max(0) as u64 / 4096;
            stat.f_bavail = stat.f_bfree;
            stat.f_namemax = 255;
            unsafe { ptr::write(out, stat) };
            0
        }
        Err(e) => -e,
    }
}
unsafe extern "C" fn flush(path: *const c_char, file: *mut HostFuseFile) -> i32 {
    if file.is_null() {
        return -22;
    }
    let result = unsafe {
        name(path).and_then(|p| {
            client().call(J::obj([
                ("op", "unlock-owner".into()),
                ("path", p.into()),
                ("file", ((*file).fh as i64).into()),
                ("owner", (*file).lock_owner.to_string().into()),
            ]))
        })
    };
    match result {
        Ok(_) | Err(95) => 0,
        Err(e) => -e,
    }
}
unsafe extern "C" fn fsync(path: *const c_char, _: i32, file: *mut HostFuseFile) -> i32 {
    if file.is_null() {
        return -22;
    }
    unsafe {
        name(path).and_then(|p| {
            client().call(J::obj([
                ("op", "flush".into()),
                ("path", p.into()),
                ("file", ((*file).fh as i64).into()),
            ]))
        })
    }
    .map(|_| 0)
    .unwrap_or_else(|e| -e)
}
unsafe extern "C" fn initialize(
    connection: *mut HostFuseConnection,
    config: *mut c_void,
) -> *mut c_void {
    if !connection.is_null() {
        unsafe {
            (*connection).max_read = 1024 * 1024;
            (*connection).max_write = 1024 * 1024;
        }
    }
    if !config.is_null() {
        unsafe {
            (*config.cast::<HostFuseConfig>()).use_ino = 1;
        }
    }
    unsafe { (*fuse_get_context()).private_data }
}
/// systemd runs this even after SIGKILL, when neither Rust Drop nor libfuse's
/// own auto-unmount watcher is guaranteed to survive the unit's cgroup kill.
pub fn cleanup() -> Result<(), String> {
    super::location::cleanup();
    let root =
        PathBuf::from(std::env::var("FNRDP_HOST_RUNTIME").map_err(|_| "Missing device runtime")?);
    let folder = root.join("Client devices");
    let mounts = fs::read_to_string("/proc/self/mountinfo").map_err(|e| e.to_string())?;
    let encoded = folder
        .to_string_lossy()
        .replace('\\', "\\134")
        .replace(' ', "\\040")
        .replace('\t', "\\011")
        .replace('\n', "\\012");
    if mounts.lines().any(|line| {
        let Some((fields, fs)) = line.split_once(" - ") else {
            return false;
        };
        fields.split_whitespace().nth(4) == Some(encoded.as_str())
            && fs.split_whitespace().next() == Some("fuse.fnrdp")
    }) {
        let output = Command::new("/usr/bin/fusermount3")
            .args(["-u", "-z", "--"])
            .arg(&folder)
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into());
        }
    }
    let _ = fs::remove_dir(&folder);
    Ok(())
}

pub fn run(socket: &str) -> Result<(), String> {
    let root =
        PathBuf::from(std::env::var("FNRDP_HOST_RUNTIME").map_err(|_| "Missing device runtime")?);
    if root.join("devices.sock") != std::path::Path::new(socket) {
        return Err("Invalid device socket path".into());
    }
    let stream = UnixStream::connect(socket).map_err(|e| e.to_string())?;
    if !same_user(&stream) {
        return Err("The folder host belongs to another account".into());
    }
    stream
        .set_read_timeout(Some(Duration::from_secs(25)))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(3)))
        .map_err(|e| e.to_string())?;
    let client = Arc::new(Client {
        socket: Mutex::new(stream),
        failed: AtomicBool::new(false),
        directories: Mutex::new(BTreeMap::new()),
    });
    let folder = root.join("Client devices");
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    if fs::symlink_metadata(&folder)
        .map_err(|e| e.to_string())?
        .file_type()
        .is_symlink()
    {
        return Err("Refusing a redirected-folder symlink".into());
    }
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    let name = CString::new(folder.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
    let options=[CString::new("fnrdp-drives").unwrap(),CString::new("-o").unwrap(),CString::new("auto_unmount,default_permissions,fsname=FNRDP,subtype=fnrdp,max_read=1048576,attr_timeout=0,entry_timeout=0,negative_timeout=0").unwrap()];
    let mut argv = options
        .iter()
        .map(|a| a.as_ptr().cast_mut())
        .collect::<Vec<_>>();
    let mut args: HostFuseArgs = zero();
    args.argc = argv.len() as i32;
    args.argv = argv.as_mut_ptr();
    let mut ops: HostFuseOperations = zero();
    ops.init = Some(initialize);
    ops.lock = Some(lock);
    ops.readlink = Some(readlink);
    ops.symlink = Some(symlink);
    ops.link = Some(link);
    ops.chown = Some(chown);
    ops.getxattr = Some(getxattr);
    ops.setxattr = Some(setxattr);
    ops.listxattr = Some(listxattr);
    ops.removexattr = Some(removexattr);
    ops.getattr = Some(getattr);
    ops.readdir = Some(readdir);
    ops.open = Some(open);
    ops.create = Some(create);
    ops.read = Some(read);
    ops.write = Some(write);
    ops.release = Some(release);
    ops.mkdir = Some(mkdir);
    ops.unlink = Some(unlink);
    ops.rmdir = Some(rmdir);
    ops.rename = Some(rename);
    ops.truncate = Some(truncate);
    ops.chmod = Some(chmod);
    ops.utimens = Some(utimens);
    ops.statfs = Some(statfs);
    ops.flush = Some(flush);
    ops.fsync = Some(fsync);
    let fuse = unsafe {
        fuse_new_31(
            &mut args,
            &ops,
            std::mem::size_of::<HostFuseOperations>(),
            Arc::as_ptr(&client).cast_mut().cast(),
        )
    };
    unsafe { fuse_opt_free_args(&mut args) };
    if fuse.is_null() {
        return Err("Cannot initialize the client-folder filesystem".into());
    }
    if unsafe { fuse_mount(fuse, name.as_ptr()) } != 0 {
        unsafe { fuse_destroy(fuse) };
        return Err("Cannot mount redirected client folders".into());
    }
    unsafe {
        super::super::signal(15, stop);
        super::super::signal(2, stop);
    }
    let handle = AtomicUsize::new(fuse as usize);
    let thread_client = client.clone();
    let location_folder = folder.clone();
    let watcher = thread::spawn(move || {
        let mut location = None;
        let mut location_failed = false;
        while !STOP.load(Ordering::Acquire) && !thread_client.failed.load(Ordering::Acquire) {
            match thread_client.call(request("ping", "/")) {
                Ok(shared) if shared.bool() && location.is_none() && !location_failed => {
                    let name = thread_client
                        .call(request("list", "/"))
                        .ok()
                        .and_then(|rows| rows.arr().first().map(|r| r["name"].str().to_owned()));
                    let Some(name) = name.filter(|n| {
                        !n.is_empty()
                            && !n.contains('/')
                            && !n.contains('\\')
                            && n != "."
                            && n != ".."
                    }) else {
                        continue;
                    };
                    match super::location::Location::show(&location_folder, &name) {
                        Ok(value) => location = Some(value),
                        Err(error) => {
                            eprintln!("Cannot advertise client folders in Dolphin: {error}");
                            location_failed = true;
                        }
                    }
                }
                Ok(shared) if !shared.bool() => {
                    location.take();
                    location_failed = false;
                }
                Ok(_) => (),
                Err(_) => break,
            }
            thread::sleep(Duration::from_millis(500));
        }
        drop(location);
        let fuse = handle.load(Ordering::Acquire) as *mut c_void;
        unsafe {
            fuse_exit(fuse);
            fuse_unmount(fuse);
        }
    });
    eprintln!("Client folders mounted at {}", folder.display());
    let result = unsafe { fuse_loop_mt_31(fuse, 0) };
    STOP.store(true, Ordering::Release);
    let _ = watcher.join();
    unsafe { fuse_destroy(fuse) };
    let _ = fs::remove_dir(&folder);
    if result == 0 {
        Ok(())
    } else {
        Err("The redirected folder connection ended".into())
    }
}
