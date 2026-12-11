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
            net::{UnixDatagram, UnixListener, UnixStream},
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
pub struct ReadRequest {
    pub generation: String,
    pub index: u32,
    pub file: fs::File,
    marker: PathBuf,
}
impl ReadRequest {
    fn parse(root: &Path, bytes: &[u8], file: fs::File) -> Result<Self, String> {
        let value = J::parse(bytes)?;
        let generation = value["generation"].str();
        let id = value["id"].str();
        if !generation
            .strip_prefix("clipboard-")
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
            || id.len() != 32
            || !id.bytes().all(|c| c.is_ascii_hexdigit())
        {
            return Err("Invalid clipboard reader identity".into());
        }
        let marker = root.join(generation).join(format!(".reader-{id}"));
        if !marker.is_file() {
            return Err("Clipboard reader already closed".into());
        }
        Ok(Self {
            generation: generation.into(),
            index: value["index"]
                .str()
                .parse()
                .map_err(|_| "Invalid clipboard file index")?,
            file,
            marker,
        })
    }
    pub fn active(&self) -> bool {
        self.marker.is_file()
    }
    pub fn finish(&self, ok: bool) {
        if self.active() {
            let _ = fs::write(
                self.marker
                    .with_extension(if ok { "done" } else { "failed" }),
                b"1",
            );
        }
    }
}
struct Streaming {
    home: PathBuf,
    requests: UnixDatagram,
    handles: Mutex<BTreeMap<u64, Arc<Reader>>>,
    next: std::sync::atomic::AtomicU64,
}
struct Reader {
    stage: super::transfer_stage::Stage,
    marker: PathBuf,
    request: Vec<u8>,
    socket: UnixDatagram,
    requested: Mutex<bool>,
    size: u64,
}
impl Reader {
    fn read(
        &self,
        bytes: &mut [u8],
        offset: u64,
        stopping: &AtomicBool,
        interrupted: impl Fn() -> bool,
    ) -> Result<usize, i32> {
        if offset >= self.size || bytes.is_empty() {
            return Ok(0);
        }
        {
            let mut requested = self.requested.lock().map_err(|_| 5)?;
            if !*requested {
                super::transfer_stage::send_file(&self.socket, &self.request, &self.stage.file)
                    .map_err(|_| 5)?;
                *requested = true;
            }
        }
        let count = (self.size - offset).min(bytes.len() as u64) as usize;
        let started = Instant::now();
        loop {
            if stopping.load(Ordering::Acquire) || self.marker.with_extension("failed").exists() {
                return Err(5);
            }
            if interrupted() {
                return Err(4);
            }
            if self
                .stage
                .file
                .metadata()
                .is_ok_and(|m| m.len() >= offset + count as u64)
            {
                self.stage
                    .file
                    .read_exact_at(&mut bytes[..count], offset)
                    .map_err(|_| 5)?;
                return Ok(count);
            }
            if self.marker.with_extension("done").exists()
                || started.elapsed() > Duration::from_secs(120)
            {
                return Err(5);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.marker);
        let _ = fs::remove_file(self.marker.with_extension("done"));
        let _ = fs::remove_file(self.marker.with_extension("failed"));
    }
}
pub struct View {
    requests: UnixDatagram,
    root: PathBuf,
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
        let requests = UnixDatagram::bind(root.join("requests.sock")).map_err(|e| e.to_string())?;
        requests.set_nonblocking(true).map_err(|e| e.to_string())?;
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
                            requests,
                            root: root.to_owned(),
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
    pub fn request(&self) -> Result<Option<ReadRequest>, String> {
        let Some((bytes, file)) =
            super::transfer_stage::receive_file(&self.requests).map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        ReadRequest::parse(&self.root, &bytes, file).map(Some)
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
        let _ = fs::remove_file(self.root.join("requests.sock"));
    }
}
#[derive(Clone)]
struct Entry {
    modified: (i64, i64),
    index: Option<u32>,
    directory: bool,
    size: u64,
}
type Entries = Arc<BTreeMap<String, Entry>>;
struct Tree {
    root: PathBuf,
    manifests: Mutex<BTreeMap<String, Entries>>,
    stopping: AtomicBool,
    streaming: Option<Streaming>,
}
impl Tree {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            manifests: Mutex::new(BTreeMap::new()),
            stopping: AtomicBool::new(false),
            streaming: None,
        }
    }
    fn streaming(root: PathBuf, home: PathBuf, requests: UnixDatagram) -> Self {
        let mut tree = Self::new(root);
        tree.streaming = Some(Streaming {
            home,
            requests,
            handles: Mutex::new(BTreeMap::new()),
            next: std::sync::atomic::AtomicU64::new(1),
        });
        tree
    }
    fn open_reader(&self, path: &str, entry: &Entry) -> Result<u64, i32> {
        let Some(streaming) = &self.streaming else {
            return Ok(0);
        };
        let index = entry.index.ok_or(5)?;
        let (base, _, _) = self.entries(path)?;
        let id = crate::crypto::hex(&crate::crypto::random::<16>().map_err(|_| 5)?);
        let stage =
            super::transfer_stage::Stage::new(&streaming.home, entry.size).map_err(|_| 5)?;
        let marker = base.join(format!(".reader-{id}"));
        let request = J::obj([
            (
                "generation",
                base.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
                    .into(),
            ),
            ("index", index.to_string().into()),
            ("id", id.into()),
        ])
        .encode()
        .into_bytes();
        let reader = Arc::new(Reader {
            stage,
            marker,
            request,
            socket: streaming.requests.try_clone().map_err(|_| 5)?,
            requested: Mutex::new(false),
            size: entry.size,
        });
        fs::write(&reader.marker, b"1").map_err(|_| 5)?;
        let handle = streaming.next.fetch_add(1, Ordering::Relaxed);
        streaming
            .handles
            .lock()
            .map_err(|_| 5)?
            .insert(handle, reader);
        Ok(handle)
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
        let manifest = J::parse_file_metadata(&bytes).map_err(|_| 5)?;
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
                        modified: timestamp_now(),
                        index: None,
                        directory: true,
                        size: 0,
                    });
                parent = p.parent();
            }
            entries.insert(
                name,
                Entry {
                    modified: entry["mtime"].str().parse::<i64>().ok()
                        .zip(Some(entry["mtime_ns"].int()).filter(|n| (0..1_000_000_000).contains(n)))
                        .unwrap_or_else(timestamp_now),
                    index: entry["index"].str().parse::<u32>().ok(),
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
                modified: timestamp_now(),
                index: None,
                directory: true,
                size: 0,
            });
        }
        let (_, relative, entries) = self.entries(path)?;
        if relative.is_empty() {
            return Ok(Entry {
                modified: timestamp_now(),
                index: None,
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
fn timestamp_now() -> (i64, i64) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    (now.as_secs() as i64, i64::from(now.subsec_nanos()))
}
fn stat(entry: &Entry) -> HostStat {
    let mut stat: HostStat = zero();
    // The mount and open callback enforce read-only access. Report ordinary
    // owner permissions so native copy jobs create writable destination files.
    stat.st_mode = if entry.directory { 0o40700 } else { 0o100600 };
    stat.st_nlink = if entry.directory { 2 } else { 1 };
    stat.st_uid = auth::uid();
    stat.st_gid = unsafe { getgid() };
    stat.st_atim.tv_sec = entry.modified.0;
    stat.st_atim.tv_nsec = entry.modified.1;
    stat.st_mtim = stat.st_atim;
    stat.st_ctim = stat.st_atim;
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
                            modified: timestamp_now(),
                            index: None,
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
                        modified: timestamp_now(),
                        index: None,
                        directory: true,
                        size: 0,
                    },
                ),
                (
                    "..".to_string(),
                    Entry {
                        modified: timestamp_now(),
                        index: None,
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
        Ok(entry) if !entry.directory => {
            let tree = unsafe { tree() };
            let path = unsafe { name(path).unwrap() };
            match tree.open_reader(&path, &entry) {
                Ok(handle) => {
                    unsafe { (*file).fh = handle };
                    0
                }
                Err(error) => -error,
            }
        }
        Ok(_) => -21,
        Err(error) => -error,
    }
}
unsafe extern "C" fn read(
    path: *const c_char,
    out: *mut c_char,
    size: usize,
    offset: i64,
    file: *mut HostFuseFile,
) -> i32 {
    if out.is_null() || size > 1024 * 1024 || offset < 0 {
        return -22;
    }
    match unsafe { name(path) }.and_then(|path| unsafe {
        if let Some(streaming) = &tree().streaming {
            if file.is_null() {
                return Err(22);
            }
            let reader = streaming
                .handles
                .lock()
                .map_err(|_| 5)?
                .get(&(*file).fh)
                .cloned()
                .ok_or(5)?;
            return reader.read(
                std::slice::from_raw_parts_mut(out.cast(), size),
                offset as u64,
                &tree().stopping,
                || fuse_interrupted() != 0,
            );
        }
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
unsafe extern "C" fn release(_: *const c_char, file: *mut HostFuseFile) -> i32 {
    if file.is_null() {
        return -22;
    }
    if let Some(streaming) = unsafe { &tree().streaming } {
        match streaming.handles.lock() {
            Ok(mut handles) => {
                handles.remove(&unsafe { (*file).fh });
            }
            Err(_) => return -5,
        }
    }
    0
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
    let _lease = super::transfer_stage::SessionLease::new()?;
    let home = super::transfer_stage::home()?;
    super::transfer_stage::reclaim(&home)
        .map_err(|e| format!("Clipboard transfer cleanup: {e}"))?;
    let requests = UnixDatagram::unbound().map_err(|e| e.to_string())?;
    requests
        .connect(root.join("requests.sock"))
        .map_err(|e| e.to_string())?;
    let state = Tree::streaming(root.to_owned(), home, requests);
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
    ops.release = Some(release);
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
        let labels_state = &state;
        scope.spawn(move || {
            match super::file_progress::SourceLabels::new(&labels_state.root.join("view")) {
                Ok(mut labels) => {
                    while !labels_state.stopping.load(Ordering::Acquire) {
                        labels.poll();
                    }
                }
                Err(error) => eprintln!("Clipboard progress: {error}"),
            }
        });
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
            modified: timestamp_now(),
            index: None,
            directory: false,
            size: 8,
        });
        let directory = stat(&Entry {
            modified: timestamp_now(),
            index: None,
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
    fn clipboard_stat_exposes_manifest_timestamps_and_never_defaults_to_epoch() {
        let (tree, base) = fixture();
        let manifest = J::Array(vec![J::obj([
            ("name", "dated.txt".into()), ("directory", false.into()),
            ("size", "3".into()), ("mtime", "946684800".into()),
            ("mtime_ns", 123456700i64.into()),
        ]), J::obj([
            ("name", "undated.txt".into()), ("directory", false.into()), ("size", "3".into()),
        ])]);
        fs::write(base.join(".manifest"), manifest.encode()).unwrap();
        let dated = stat(&tree.entry("/clipboard-123/dated.txt").unwrap());
        assert_eq!(dated.st_mtim.tv_sec, 946_684_800);
        assert_eq!(dated.st_mtim.tv_nsec, 123_456_700);
        let undated = stat(&tree.entry("/clipboard-123/undated.txt").unwrap());
        assert!(undated.st_mtim.tv_sec > 1_700_000_000);
        fs::remove_dir_all(&tree.root).unwrap();
    }
    #[test]
    fn largest_supported_file_metadata_does_not_overflow() {
        let metadata = stat(&Entry {
            modified: timestamp_now(),
            index: None,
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
    fn large_manifest_is_visible_through_the_native_file_view() {
        let (tree, base) = fixture();
        let prefix = "a".repeat(200);
        let manifest = J::Array((0..6_000).map(|index| J::obj([
            ("name", format!("{prefix}-{index}").into()),
            ("directory", false.into()),
            ("index", index.to_string().into()),
            ("size", "3".into()),
        ])).collect()).encode();
        assert!(manifest.len() > 1024 * 1024);
        fs::write(base.join(".manifest"), manifest).unwrap();
        let entry = tree.entry(&format!("/clipboard-123/{prefix}-5999")).unwrap();
        assert_eq!(entry.size, 3);
        assert_eq!(entry.index, Some(5999));
        fs::remove_dir_all(tree.root).unwrap();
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

#[cfg(test)]
mod private_payload_tests {
    use super::*;
    #[test]
    fn concurrent_readers_cancel_independently_and_repeated_paste_fetches_again() {
        let root = std::env::temp_dir().join(format!(
            "fnrdp-reader-test-{}",
            crate::crypto::hex(&crate::crypto::random::<8>().unwrap())
        ));
        let home = root.join("home");
        let base = root.join("clipboard-123");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir(&base).unwrap();
        fs::write(
            base.join(".manifest"),
            J::Array(vec![J::obj([
                ("name", "archive.7z".into()),
                ("size", "8".into()),
                ("directory", false.into()),
                ("index", "0".into()),
            ])])
            .encode(),
        )
        .unwrap();
        let (sender, receiver) = UnixDatagram::pair().unwrap();
        let tree = Tree::streaming(root.clone(), home.clone(), sender);
        let path = "/clipboard-123/archive.7z";
        let entry = tree.entry(path).unwrap();
        let first = tree.open_reader(path, &entry).unwrap();
        let second = tree.open_reader(path, &entry).unwrap();
        assert_eq!(fs::read_dir(&home).unwrap().count(), 2);
        let handles = &tree.streaming.as_ref().unwrap().handles;
        handles.lock().unwrap().remove(&first);
        assert_eq!(fs::read_dir(&home).unwrap().count(), 1);
        for handle in [second, tree.open_reader(path, &entry).unwrap()] {
            let reader = handles.lock().unwrap().get(&handle).cloned().unwrap();
            std::thread::scope(|scope| {
                let reading = scope.spawn(|| {
                    let mut bytes = [0; 8];
                    assert_eq!(reader.read(&mut bytes, 0, &tree.stopping, || false), Ok(8));
                    assert_eq!(&bytes, b"abcdefgh");
                });
                let (bytes, file) = super::super::transfer_stage::receive_file(&receiver)
                    .unwrap()
                    .unwrap();
                let mut request = ReadRequest::parse(&root, &bytes, file).unwrap();
                assert_eq!(request.index, 0);
                request.file.write_all(b"abcdefgh").unwrap();
                request.finish(true);
                reading.join().unwrap();
            });
            handles.lock().unwrap().remove(&handle);
            drop(reader);
        }
        assert_eq!(fs::read_dir(&home).unwrap().count(), 0);
        assert!(base.join(".manifest").is_file());
        assert!(!base.join("data").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
