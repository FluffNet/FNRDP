//! Same-user, read-only clipboard view. KIO reads wait for the actual network
//! bytes instead of observing a short temporary file as a successful copy.
use super::*;
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{FileExt, MetadataExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
};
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
    fn fuse_interrupted() -> i32;
    fn getgid() -> u32;
}
fn same_user(stream: &UnixStream) -> bool {
    let mut credentials = [0u32; 3];
    let mut size = 12u32;
    unsafe {
        getsockopt(
            stream.as_raw_fd(),
            1,
            17,
            credentials.as_mut_ptr().cast(),
            &mut size,
        ) == 0
            && size == 12
            && credentials[1] == auth::uid()
    }
}
fn valid_root(root: &Path) -> bool {
    root.is_absolute()
        && root
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("clipboard-session-"))
        && fs::symlink_metadata(root).is_ok_and(|meta| {
            meta.is_dir() && meta.uid() == auth::uid() && meta.permissions().mode() & 0o077 == 0
        })
}
struct SocketPath(PathBuf);
impl Drop for SocketPath {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
pub struct View {
    control: UnixStream,
    unit: String,
    path: PathBuf,
    socket: PathBuf,
}
impl View {
    pub fn start(root: &Path) -> Result<Self, String> {
        if !valid_root(root) {
            return Err("Invalid clipboard view root".into());
        }
        let socket = root.join("view.sock");
        let listener = UnixListener::bind(&socket).map_err(|e| e.to_string())?;
        let _socket_path = SocketPath(socket.clone());
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let nonce = crate::crypto::hex(&crate::crypto::random::<8>()?);
        let unit = format!("fnrdp-clipboard-{}-{nonce}.service", std::process::id());
        let binary =
            std::env::var("FNRDP_FILE_VIEW_HOST").unwrap_or_else(|_| "/usr/bin/fnrdp-host".into());
        let output = Command::new("/usr/bin/systemd-run")
            .args([
                "--user",
                "--quiet",
                "--collect",
                &format!("--unit={unit}"),
                "--property=TimeoutStopSec=5",
                &format!(
                    "--property=ExecStopPost={binary} --unmount-clipboard {}",
                    root.display()
                ),
                &binary,
                "--mount-clipboard",
            ])
            .arg(root)
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into());
        }
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(5) {
            match listener.accept() {
                Ok((mut stream, _)) if same_user(&stream) => {
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .map_err(|e| e.to_string())?;
                    let mut ready = [0; 5];
                    if stream.read_exact(&mut ready).is_ok() && &ready == b"ready" {
                        return Ok(Self {
                            control: stream,
                            unit,
                            path: root.join("view"),
                            socket,
                        });
                    }
                    break;
                }
                Ok(_) => continue,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(_) => break,
            }
        }
        let _ = Command::new("/usr/bin/systemctl")
            .args(["--user", "stop", &unit])
            .status();
        let _ = fs::remove_file(&socket);
        Err("Clipboard streaming view did not become ready".into())
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
}
impl Drop for View {
    fn drop(&mut self) {
        let _ = self.control.shutdown(std::net::Shutdown::Both);
        let _ = Command::new("/usr/bin/systemctl")
            .args(["--user", "stop", &self.unit])
            .status();
        let _ = fs::remove_file(&self.socket);
    }
}
#[derive(Clone)]
struct Entry {
    directory: bool,
    size: u64,
}
type Entries = Arc<BTreeMap<String, Entry>>;
struct Tree {
    root: PathBuf,
    manifests: Mutex<BTreeMap<String, Entries>>,
    stopping: AtomicBool,
}
impl Tree {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            manifests: Mutex::new(BTreeMap::new()),
            stopping: AtomicBool::new(false),
        }
    }
    fn entries(&self, path: &str) -> Result<(PathBuf, String, Entries), i32> {
        let mut parts = Path::new(path).components();
        if parts.next() != Some(Component::RootDir) {
            return Err(22);
        }
        let generation = match parts.next() {
            Some(Component::Normal(value)) => value.to_str().ok_or(84)?,
            _ => return Err(2),
        };
        if !generation
            .strip_prefix("clipboard-")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
        {
            return Err(2);
        }
        let mut relative = Vec::new();
        for part in parts {
            match part {
                Component::Normal(value) => relative.push(value.to_str().ok_or(84)?),
                _ => return Err(22),
            }
        }
        let base = self.root.join(generation);
        if !base.join(".manifest").is_file() {
            return Err(5);
        }
        if let Some(entries) = self
            .manifests
            .lock()
            .map_err(|_| 5)?
            .get(generation)
            .cloned()
        {
            return Ok((base, relative.join("/"), entries));
        }
        let bytes = fs::read(base.join(".manifest")).map_err(|_| 5)?;
        if bytes.len() > 1024 * 1024 {
            return Err(5);
        }
        let manifest = J::parse(&bytes).map_err(|_| 5)?;
        let mut entries = BTreeMap::new();
        for entry in manifest.arr() {
            let name = entry["name"].str();
            if !crate::files::valid_relative(name) {
                return Err(5);
            }
            let name = name.replace('\\', "/");
            let mut parent = Path::new(&name).parent();
            while let Some(p) = parent.filter(|p| !p.as_os_str().is_empty()) {
                entries
                    .entry(p.to_string_lossy().into_owned())
                    .or_insert(Entry {
                        directory: true,
                        size: 0,
                    });
                parent = p.parent();
            }
            entries.insert(
                name,
                Entry {
                    directory: entry["directory"].bool(),
                    size: entry["size"]
                        .str()
                        .parse::<u64>()
                        .ok()
                        .filter(|n| *n <= i64::MAX as u64)
                        .ok_or(5)?,
                },
            );
        }
        let entries = Arc::new(entries);
        self.manifests
            .lock()
            .map_err(|_| 5)?
            .insert(generation.into(), entries.clone());
        Ok((base, relative.join("/"), entries))
    }
    fn entry(&self, path: &str) -> Result<Entry, i32> {
        if path == "/" {
            return Ok(Entry {
                directory: true,
                size: 0,
            });
        }
        let (_, relative, entries) = self.entries(path)?;
        if relative.is_empty() {
            return Ok(Entry {
                directory: true,
                size: 0,
            });
        }
        entries.get(&relative).cloned().ok_or(2)
    }
    fn read(
        &self,
        path: &str,
        data: &mut [u8],
        offset: u64,
        interrupted: impl Fn() -> bool,
    ) -> Result<usize, i32> {
        let (base, relative, entries) = self.entries(path)?;
        let entry = entries.get(&relative).ok_or(2)?;
        if entry.directory {
            return Err(21);
        }
        if offset >= entry.size {
            return Ok(0);
        }
        let count = (entry.size - offset).min(data.len() as u64) as usize;
        let until = offset + count as u64;
        let started = Instant::now();
        // The marker also lets clipboard replacement retain an actively pasted
        // generation rather than abort its pinned source.
        fs::write(base.join(".reading"), b"1").map_err(|_| 5)?;
        loop {
            if self.stopping.load(Ordering::Acquire) {
                return Err(5);
            }
            if interrupted() {
                let _ = fs::write(base.join(".cancelled"), b"cancelled");
                return Err(4);
            }
            if !base.join(".manifest").is_file() || base.join(".failed").exists() {
                return Err(5);
            }
            if let Ok(file) = fs::OpenOptions::new()
                .read(true)
                .custom_flags(0x20000)
                .open(base.join("data").join(&relative))
            {
                if file.metadata().is_ok_and(|meta| meta.len() >= until) {
                    file.read_exact_at(&mut data[..count], offset)
                        .map_err(|_| 5)?;
                    return Ok(count);
                }
            }
            if base.join(".complete").exists() || started.elapsed() > Duration::from_secs(120) {
                return Err(5);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
use std::os::unix::fs::OpenOptionsExt;
unsafe fn tree<'a>() -> &'a Tree {
    unsafe { &*(*fuse_get_context()).private_data.cast::<Tree>() }
}
unsafe fn name(path: *const c_char) -> Result<String, i32> {
    if path.is_null() {
        return Err(22);
    }
    unsafe { std::ffi::CStr::from_ptr(path) }
        .to_str()
        .map(str::to_owned)
        .map_err(|_| 84)
}
fn stat(entry: &Entry) -> HostStat {
    let mut stat: HostStat = zero();
    // The mount and open callback enforce read-only access. Report ordinary
    // owner permissions so native copy jobs create writable destination files.
    stat.st_mode = if entry.directory { 0o40700 } else { 0o100600 };
    stat.st_nlink = if entry.directory { 2 } else { 1 };
    stat.st_uid = auth::uid();
    stat.st_gid = unsafe { getgid() };
    stat.st_size = entry.size as i64;
    stat.st_blksize = 131072;
    stat.st_blocks = entry.size.div_ceil(512) as i64;
    stat
}
unsafe extern "C" fn getattr(path: *const c_char, out: *mut HostStat, _: *mut HostFuseFile) -> i32 {
    if out.is_null() {
        return -22;
    }
    match unsafe { name(path).and_then(|path| tree().entry(&path)) } {
        Ok(entry) => {
            unsafe { ptr::write(out, stat(&entry)) };
            0
        }
        Err(error) => -error,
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
    let Some(fill) = fill else {
        return -22;
    };
    let result = unsafe { name(path) }.and_then(|path| {
        let tree = unsafe { tree() };
        let mut rows = BTreeMap::new();
        if path == "/" {
            for file in fs::read_dir(&tree.root).map_err(|_| 5)? {
                let file = file.map_err(|_| 5)?;
                let name = file.file_name().to_string_lossy().into_owned();
                if tree.entries(&format!("/{name}")).is_ok() {
                    rows.insert(
                        name,
                        Entry {
                            directory: true,
                            size: 0,
                        },
                    );
                }
            }
        } else {
            let (_, relative, entries) = tree.entries(&path)?;
            for (name, entry) in entries.iter() {
                if Path::new(&name)
                    .parent()
                    .unwrap_or(Path::new(""))
                    .to_string_lossy()
                    == relative
                {
                    rows.insert(
                        Path::new(&name)
                            .file_name()
                            .unwrap()
                            .to_string_lossy()
                            .into_owned(),
                        entry.clone(),
                    );
                }
            }
        }
        Ok(rows)
    });
    match result {
        Err(error) => -error,
        Ok(rows) => {
            let rows = [
                (
                    ".".to_string(),
                    Entry {
                        directory: true,
                        size: 0,
                    },
                ),
                (
                    "..".to_string(),
                    Entry {
                        directory: true,
                        size: 0,
                    },
                ),
            ]
            .into_iter()
            .chain(rows);
            for (index, (name, entry)) in rows.enumerate().skip(offset.max(0) as usize) {
                let Ok(name) = CString::new(name) else {
                    continue;
                };
                if unsafe { fill(buffer, name.as_ptr(), &stat(&entry), (index + 1) as i64, 0) } != 0
                {
                    break;
                }
            }
            0
        }
    }
}
unsafe extern "C" fn open(path: *const c_char, file: *mut HostFuseFile) -> i32 {
    if file.is_null() {
        return -22;
    }
    if unsafe { (*file).flags } & 3 != 0 {
        return -30;
    }
    match unsafe { name(path).and_then(|path| tree().entry(&path)) } {
        Ok(entry) if !entry.directory => 0,
        Ok(_) => -21,
        Err(error) => -error,
    }
}
unsafe extern "C" fn read(
    path: *const c_char,
    out: *mut c_char,
    size: usize,
    offset: i64,
    _: *mut HostFuseFile,
) -> i32 {
    if out.is_null() || size > 1024 * 1024 || offset < 0 {
        return -22;
    }
    match unsafe { name(path) }.and_then(|path| unsafe {
        tree().read(
            &path,
            std::slice::from_raw_parts_mut(out.cast(), size),
            offset as u64,
            || fuse_interrupted() != 0,
        )
    }) {
        Ok(count) => count as i32,
        Err(error) => -error,
    }
}
pub fn cleanup(root: &Path) -> Result<(), String> {
    if !valid_root(root) {
        return Err("Invalid clipboard cleanup root".into());
    }
    let mount = root.join("view");
    let _ = Command::new("/usr/bin/fusermount3")
        .args(["-u", "-z", "--"])
        .arg(&mount)
        .output();
    let _ = fs::remove_dir(mount);
    Ok(())
}
pub fn run(root: &Path) -> Result<(), String> {
    if !valid_root(root) {
        return Err("Invalid clipboard mount root".into());
    }
    let mut control = UnixStream::connect(root.join("view.sock")).map_err(|e| e.to_string())?;
    if !same_user(&control) {
        return Err("Clipboard controller belongs to another account".into());
    }
    let mount = root.join("view");
    fs::create_dir(&mount).map_err(|e| e.to_string())?;
    fs::set_permissions(&mount, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    let state = Tree::new(root.to_owned());
    let options = [CString::new("fnrdp-clipboard").unwrap(), CString::new("-o").unwrap(), CString::new("ro,auto_unmount,default_permissions,fsname=FNRDP-Clipboard,subtype=fnrdp-clipboard,attr_timeout=0,entry_timeout=0,negative_timeout=0").unwrap()];
    let mut argv: Vec<_> = options.iter().map(|v| v.as_ptr().cast_mut()).collect();
    let mut args: HostFuseArgs = zero();
    args.argc = argv.len() as i32;
    args.argv = argv.as_mut_ptr();
    let mut ops: HostFuseOperations = zero();
    ops.getattr = Some(getattr);
    ops.readdir = Some(readdir);
    ops.open = Some(open);
    ops.read = Some(read);
    let fuse = unsafe {
        fuse_new_31(
            &mut args,
            &ops,
            std::mem::size_of::<HostFuseOperations>(),
            (&state as *const Tree).cast_mut().cast(),
        )
    };
    unsafe { fuse_opt_free_args(&mut args) };
    if fuse.is_null() {
        return Err("Cannot initialize clipboard streaming view".into());
    }
    let mount_name =
        CString::new(mount.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
    if unsafe { fuse_mount(fuse, mount_name.as_ptr()) } != 0 {
        unsafe { fuse_destroy(fuse) };
        return Err("Cannot mount clipboard streaming view".into());
    }
    control.write_all(b"ready").map_err(|e| e.to_string())?;
    let handle = fuse as usize;
    let unmounted = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let closing = control.try_clone().unwrap();
        let unmounted = &unmounted;
        let state = &state;
        let watcher = scope.spawn(move || {
            let mut byte = [0];
            let _ = control.read(&mut byte);
            state.stopping.store(true, Ordering::Release);
            unsafe {
                fuse_exit(handle as *mut c_void);
                if !unmounted.swap(true, Ordering::AcqRel) {
                    fuse_unmount(handle as *mut c_void);
                }
            }
        });
        unsafe { fuse_loop_mt_31(fuse, 0) };
        let _ = closing.shutdown(std::net::Shutdown::Both);
        let _ = watcher.join();
    });
    unsafe {
        if !unmounted.swap(true, Ordering::AcqRel) {
            fuse_unmount(fuse);
        }
        fuse_destroy(fuse);
    }
    let _ = fs::remove_dir(mount);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copied_files_remain_writable_but_the_virtual_source_rejects_writes() {
        let file = stat(&Entry {
            directory: false,
            size: 8,
        });
        let directory = stat(&Entry {
            directory: true,
            size: 0,
        });
        assert_eq!(file.st_mode & 0o777, 0o600);
        assert_eq!(directory.st_mode & 0o777, 0o700);
        let mut opened: HostFuseFile = zero();
        opened.flags = 1;
        assert_eq!(unsafe { open(ptr::null(), &mut opened) }, -30);
    }
    #[test]
    fn largest_supported_file_metadata_does_not_overflow() {
        let metadata = stat(&Entry {
            directory: false,
            size: i64::MAX as u64,
        });
        assert_eq!(metadata.st_size, i64::MAX);
        assert_eq!(metadata.st_blocks, (i64::MAX as u64).div_ceil(512) as i64);
    }
    fn fixture() -> (Tree, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "fnrdp-view-test-{}",
            crate::crypto::hex(&crate::crypto::random::<8>().unwrap())
        ));
        let base = root.join("clipboard-123");
        fs::create_dir_all(base.join("data")).unwrap();
        let manifest = J::Array(
            ["a.7z", ".manifest", ".complete"]
                .into_iter()
                .map(|name| {
                    J::obj([
                        ("name", name.into()),
                        ("directory", false.into()),
                        ("size", "8".into()),
                    ])
                })
                .collect(),
        );
        fs::write(base.join(".manifest"), manifest.encode()).unwrap();
        (Tree::new(root), base)
    }
    #[test]
    fn stream_waits_for_real_bytes_and_never_returns_partial_eof() {
        let (tree, base) = fixture();
        fs::write(base.join("data/a.7z"), b"ab").unwrap();
        std::thread::scope(|scope| {
            let job = scope.spawn(|| {
                let mut bytes = [0; 8];
                assert_eq!(
                    tree.read("/clipboard-123/a.7z", &mut bytes, 0, || false)
                        .unwrap(),
                    8
                );
                assert_eq!(&bytes, b"abcdefgh");
            });
            while !base.join(".reading").exists() {
                std::thread::yield_now();
            }
            assert!(!job.is_finished());
            fs::OpenOptions::new()
                .append(true)
                .open(base.join("data/a.7z"))
                .unwrap()
                .write_all(b"cdefgh")
                .unwrap();
            job.join().unwrap();
        });
        let mut bytes = [0; 8];
        assert_eq!(
            tree.read("/clipboard-123/a.7z", &mut bytes, 8, || false),
            Ok(0)
        );
        fs::remove_dir_all(tree.root).unwrap();
    }
    #[test]
    fn cancelled_or_failed_streams_error_and_metadata_names_remain_ordinary_files() {
        let (tree, base) = fixture();
        let mut bytes = [0; 8];
        assert_eq!(
            tree.read("/clipboard-123/a.7z", &mut bytes, 0, || true),
            Err(4)
        );
        fs::write(base.join(".failed"), b"cancelled").unwrap();
        assert_eq!(
            tree.read("/clipboard-123/a.7z", &mut bytes, 0, || false),
            Err(5)
        );
        fs::remove_file(base.join(".failed")).unwrap();
        fs::write(base.join("data/.manifest"), b"ordinary").unwrap();
        assert_eq!(
            tree.read("/clipboard-123/.manifest", &mut bytes, 0, || false),
            Ok(8)
        );
        assert_eq!(&bytes, b"ordinary");
        assert!(tree.entry("/clipboard-123/../outside").is_err());
        assert!(tree.entry("/view.sock").is_err());
        fs::write(base.join(".complete"), b"1").unwrap();
        assert_eq!(
            tree.read("/clipboard-123/a.7z", &mut bytes, 0, || false),
            Err(5)
        );
        fs::remove_dir_all(tree.root).unwrap();
    }
}

#[cfg(test)]
mod disconnect_tests {
    use super::*;
    #[test]
    fn controller_disconnect_releases_a_blocked_native_reader() {
        let root = std::env::temp_dir().join(format!(
            "fnrdp-view-disconnect-{}",
            crate::crypto::hex(&crate::crypto::random::<8>().unwrap())
        ));
        let base = root.join("clipboard-1");
        fs::create_dir_all(base.join("data")).unwrap();
        fs::write(
            base.join(".manifest"),
            J::Array(vec![J::obj([
                ("name", "file.bin".into()),
                ("directory", false.into()),
                ("size", "8".into()),
            ])])
            .encode(),
        )
        .unwrap();
        let tree = Tree::new(root.clone());
        std::thread::scope(|scope| {
            let worker =
                scope.spawn(|| tree.read("/clipboard-1/file.bin", &mut [0; 8], 0, || false));
            while !base.join(".reading").exists() {
                std::thread::yield_now();
            }
            tree.stopping.store(true, Ordering::Release);
            assert_eq!(worker.join().unwrap(), Err(5));
        });
        fs::remove_dir_all(root).unwrap();
    }
}
