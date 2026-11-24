//! Bounded-memory, 64-bit clipboard file streams in private disk-backed storage.
use std::{
    collections::{BTreeSet, VecDeque},
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
pub const BLOCK: usize = 1024 * 1024;
const MAX_REQUEST: u32 = 16 * 1024 * 1024;
pub struct Cache(PathBuf);
impl Cache {
    pub fn new() -> Result<Self, String> {
        let root =
            std::env::var("FNRDP_HOST_RUNTIME").map_err(|_| "Missing private host runtime")?;
        // Retain crash recovery for caches left by builds that staged in the
        // state directory, without placing any new payloads there.
        if let Ok(previous) = std::env::var("FNRDP_HOST_STATE") {
            if previous != root {
                Self::reclaim(Path::new(&previous));
            }
        }
        Self::at(Path::new(&root))
    }
    fn reclaim(root: &Path) {
        // A service killed during a transfer cannot run Drop. Only reclaim
        // well-formed cache directories whose process no longer exists.
        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some((pid, nonce)) = name
                    .to_str()
                    .and_then(|s| s.strip_prefix("clipboard-session-"))
                    .and_then(|s| s.split_once('-'))
                else {
                    continue;
                };
                let Ok(pid) = pid.parse::<u32>() else {
                    continue;
                };
                if nonce.len() == 16
                    && nonce.bytes().all(|b| b.is_ascii_hexdigit())
                    && entry.file_type().is_ok_and(|t| t.is_dir())
                    && entry
                        .metadata()
                        .is_ok_and(|m| m.uid() == super::auth::uid())
                    && !Path::new("/proc").join(pid.to_string()).exists()
                {
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        }
    }
    fn at(root: &Path) -> Result<Self, String> {
        Self::reclaim(root);
        let path = root.join(format!(
            "clipboard-session-{}-{}",
            std::process::id(),
            crate::crypto::hex(&crate::crypto::random::<8>()?)
        ));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|e| e.to_string())?;
        Ok(Self(path))
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
    #[cfg(test)]
    pub fn begin(&self, descriptors: &[u8]) -> Result<Incoming, String> {
        Incoming::begin_at(descriptors, &self.0)
    }
    pub fn begin_streaming(&self, descriptors: &[u8]) -> Result<Incoming, String> {
        Incoming::begin_mode(descriptors, &self.0, true)
    }
}
impl Drop for Cache {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
pub(super) fn reserve_cache(root: &Path, requested: u64) -> Result<(), String> {
    use crate::rdp::abi::HostStatVfs;
    unsafe extern "C" {
        fn statvfs(path: *const std::ffi::c_char, out: *mut HostStatVfs) -> i32;
    }
    let path =
        std::ffi::CString::new(root.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
    let mut stat: HostStatVfs = unsafe { std::mem::zeroed() };
    if unsafe { statvfs(path.as_ptr(), &mut stat) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let available = stat.f_bavail.saturating_mul(stat.f_frsize);
    if requested > available.saturating_sub(64 * 1024 * 1024) {
        return Err("Not enough free disk space for the copied files".into());
    }
    Ok(())
}
// FILETIME is 100 ns ticks since 1601; Unix metadata is seconds since 1970.
fn filetime(seconds: i64, nanoseconds: i64) -> Option<u64> {
    if !(0..1_000_000_000).contains(&nanoseconds) { return None; }
    u64::try_from((i128::from(seconds) + 11_644_473_600) * 10_000_000
        + i128::from(nanoseconds) / 100).ok()
}
struct Local {
    name: String,
    file: Option<File>,
    size: u64,
    modified: Option<u64>,
}
#[derive(Default)]
pub struct Outgoing {
    files: Vec<Local>,
}
impl Outgoing {
    pub fn pin(&self) -> Result<Self, String> {
        let mut files = Vec::with_capacity(self.files.len());
        for f in &self.files {
            files.push(Local {
                name: f.name.clone(),
                file: f
                    .file
                    .as_ref()
                    .map(File::try_clone)
                    .transpose()
                    .map_err(|e| e.to_string())?,
                size: f.size,
                modified: f.modified,
            });
        }
        Ok(Self { files })
    }
    pub fn prepare(&mut self, uris: &[u8]) -> Result<(), String> {
        self.files.clear();
        let text = std::str::from_utf8(uris).map_err(|_| "Invalid file URLs")?;
        let mut pending = VecDeque::new();
        for line in text
            .lines()
            .filter(|s| !s.trim().is_empty() && !s.starts_with('#'))
        {
            let path = decode_uri(line.trim())?;
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or("Invalid file name")?
                .to_owned();
            pending.push_back((path, name));
        }
        let mut names = BTreeSet::new();
        while let Some((path, name)) = pending.pop_front() {
            if !crate::files::valid_relative(&name)
                || !names.insert(name.to_lowercase())
            {
                return Err("Unsupported file list".into());
            }
            let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
            if metadata.file_type().is_symlink() {
                return Err("Symbolic links cannot be copied through the host clipboard".into());
            }
            if metadata.is_dir() {
                self.files.push(Local {
                    name: name.clone(),
                    file: None,
                    size: 0,
                    modified: filetime(metadata.mtime(), metadata.mtime_nsec()),
                });
                for item in fs::read_dir(path).map_err(|e| e.to_string())? {
                    let item = item.map_err(|e| e.to_string())?;
                    let child = item
                        .file_name()
                        .into_string()
                        .map_err(|_| "Invalid file name")?;
                    if child.contains('\\') {
                        return Err("Invalid file name".into());
                    }
                    pending.push_back((item.path(), format!("{name}\\{child}")));
                }
            } else if metadata.is_file() {
                let file = fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(0x20000)
                    .open(&path)
                    .map_err(|e| e.to_string())?;
                let metadata = file.metadata().map_err(|e| e.to_string())?;
                if !metadata.is_file() {
                    return Err("Unsupported file".into());
                }
                self.files.push(Local {
                    name,
                    file: Some(file),
                    size: metadata.len(),
                    modified: filetime(metadata.mtime(), metadata.mtime_nsec()),
                });
            } else {
                return Err("Only regular files and folders can be copied".into());
            }
        }
        Ok(())
    }
    pub fn available(&self) -> bool {
        !self.files.is_empty()
    }
    pub fn descriptors(&self) -> Vec<u8> {
        let Some(length) = self.files.len().checked_mul(592).and_then(|n| n.checked_add(4)) else {
            return Vec::new();
        };
        // CLIPRDR carries the complete descriptor list in a u32-sized PDU.
        if u32::try_from(length).is_err() {
            return Vec::new();
        }
        let mut bytes = Vec::with_capacity(length);
        bytes.extend_from_slice(&(self.files.len() as u32).to_le_bytes());
        for f in &self.files {
            let mut d = [0u8; 592];
            let flags: u32 = 0x44 | if f.modified.is_some() { 0x20 } else { 0 };
            d[0..4].copy_from_slice(&flags.to_le_bytes());
            if let Some(modified) = f.modified {
                d[56..64].copy_from_slice(&modified.to_le_bytes());
            }
            d[36..40]
                .copy_from_slice(&(if f.file.is_none() { 0x10u32 } else { 0x80 }).to_le_bytes());
            d[64..68].copy_from_slice(&((f.size >> 32) as u32).to_le_bytes());
            d[68..72].copy_from_slice(&(f.size as u32).to_le_bytes());
            for (i, c) in f.name.encode_utf16().enumerate() {
                d[72 + i * 2..74 + i * 2].copy_from_slice(&c.to_le_bytes());
            }
            bytes.extend_from_slice(&d);
        }
        bytes
    }
    pub fn request(&mut self, index: u32, flags: u32, offset: u64, count: u32) -> Option<Vec<u8>> {
        let f = self.files.get_mut(index as usize)?;
        if flags == 1 {
            return Some(f.size.to_le_bytes().to_vec());
        }
        if flags != 2 || count > MAX_REQUEST {
            return None;
        }
        let file = f.file.as_mut()?;
        if offset > f.size {
            return None;
        }
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut bytes = vec![0u8; u64::from(count).min(f.size - offset) as usize];
        file.read_exact(&mut bytes).ok()?;
        Some(bytes)
    }
}
fn decode_uri(uri: &str) -> Result<PathBuf, String> {
    let rest = uri
        .strip_prefix("file://")
        .ok_or("Only local file URLs are supported")?;
    let rest = rest
        .strip_prefix("localhost/")
        .map(|s| format!("/{s}"))
        .unwrap_or_else(|| rest.to_owned());
    if !rest.starts_with('/') {
        return Err("Remote file URLs are unsupported".into());
    }
    let mut out = Vec::new();
    let b = rest.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3).ok_or("Invalid URL")?)
                .map_err(|_| "Invalid URL")?;
            out.push(u8::from_str_radix(hex, 16).map_err(|_| "Invalid URL")?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    if out.contains(&0) {
        return Err("Invalid URL".into());
    }
    use std::os::unix::ffi::OsStringExt;
    Ok(PathBuf::from(std::ffi::OsString::from_vec(out)))
}
struct Remote {
    index: u32,
    path: PathBuf,
    size: u64,
    declared_size: bool,
    confirmed_size: bool,
}
#[derive(Default)]
pub struct Progress {
    pub total: u64,
    pub received: u64,
    pub files: u64,
    pub finished: u64,
    pub name: String,
}
pub struct Incoming {
    base: PathBuf,
    pending: VecDeque<Remote>,
    current: Option<(Remote, File, u64)>,
    top: Vec<String>,
    complete: bool,
    progress: Progress,
    metadata_ready: bool,
    manifest_entries: Vec<(String, bool, u64, (i64, i64))>,
    metadata_only: bool,
}
impl Incoming {
    #[cfg(test)]
    fn begin_at(bytes: &[u8], root: &Path) -> Result<Self, String> {
        Self::begin_mode(bytes, root, false)
    }
    fn begin_mode(bytes: &[u8], root: &Path, metadata_only: bool) -> Result<Self, String> {
        if bytes.len() < 4 {
            return Err("Invalid file descriptors".into());
        }
        let count = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
        if count == 0 || bytes.len().checked_sub(4) != count.checked_mul(592) {
            return Err("Invalid file descriptor count".into());
        }
        let mut names = BTreeSet::new();
        let mut descriptors = Vec::new();
        let received = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?;
        let fallback_time = (received.as_secs() as i64, i64::from(received.subsec_nanos()));
        let mut size = 0u64;
        for (index, d) in bytes[4..].chunks_exact(592).enumerate() {
            let units = d[72..592]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect::<Vec<_>>();
            let end = units
                .iter()
                .position(|v| *v == 0)
                .ok_or("Unterminated file name")?;
            let name = String::from_utf16(&units[..end]).map_err(|_| "Invalid file name")?;
            if !crate::files::valid_relative(&name) || !names.insert(name.to_lowercase()) {
                return Err("Unsafe or duplicate file name".into());
            }
            let directory = u32::from_le_bytes(d[36..40].try_into().unwrap()) & 0x10 != 0;
            let length = (u64::from(u32::from_le_bytes(d[64..68].try_into().unwrap())) << 32)
                | u64::from(u32::from_le_bytes(d[68..72].try_into().unwrap()));
            if !directory {
                size = size.checked_add(length).ok_or("File size overflow")?;
                if length > i64::MAX as u64 {
                    return Err("File exceeds the platform's filesystem size range".into());
                }
            }
            let flags = u32::from_le_bytes(d[..4].try_into().unwrap());
            let modified = if flags & 0x20 != 0 {
                let ticks = u64::from_le_bytes(d[56..64].try_into().unwrap());
                ((ticks / 10_000_000) as i64 - 11_644_473_600,
                    ((ticks % 10_000_000) * 100) as i64)
            } else { fallback_time };
            descriptors.push((index as u32, name, directory, length, flags & 0x40 != 0, modified));
        }
        if !metadata_only {
            reserve_cache(root, size)?;
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let base = root.join(format!("clipboard-{stamp}"));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&base)
            .map_err(|e| e.to_string())?;
        let mut incoming = Self {
            base,
            pending: VecDeque::new(),
            current: None,
            top: Vec::new(),
            complete: false,
            progress: Progress {
                total: size,
                ..Progress::default()
            },
            metadata_ready: false,
            metadata_only,
            manifest_entries: descriptors
                .iter()
                .map(|(_, name, directory, size, _, modified)| (name.clone(), *directory, *size, *modified))
                .collect(),
        };
        let mut top = BTreeSet::new();
        for (index, name, directory, size, declared_size, _) in descriptors {
            let path = incoming.base.join("data").join(name.replace('\\', "/"));
            let first = name.split('\\').next().unwrap();
            if top.insert(first.to_owned()) {
                incoming.top.push(crate::launch::file_url(
                    &incoming.base.join("data").join(first),
                ));
            }
            if !metadata_only {
                if let Some(parent) = path.parent() {
                    fs::DirBuilder::new()
                        .recursive(true)
                        .mode(0o700)
                        .create(parent)
                        .map_err(|e| e.to_string())?;
                }
            }
            if directory {
                if !metadata_only {
                    fs::DirBuilder::new()
                        .recursive(true)
                        .mode(0o700)
                        .create(path)
                        .map_err(|e| e.to_string())?;
                }
            } else {
                incoming.progress.files += 1;
                incoming.pending.push_back(Remote {
                    index,
                    path,
                    size,
                    declared_size,
                    // Streaming can publish the sizes supplied in the file list
                    // without a separate network round trip for every file.
                    // Verify zero sizes: native copy jobs may never read an
                    // apparently empty file, hiding a false empty descriptor.
                    confirmed_size: metadata_only && declared_size && size > 0,
                });
            }
        }
        Ok(incoming)
    }
    pub fn streaming_uris(&self, view: &Path) -> Option<Vec<u8>> {
        if !self.metadata_ready {
            return None;
        }
        let generation = self.base.file_name()?;
        let urls: Option<Vec<_>> = self
            .top
            .iter()
            .map(|url| {
                let path = decode_uri(url).ok()?;
                Some(crate::launch::file_url(
                    &view.join(generation).join(path.file_name()?),
                ))
            })
            .collect();
        Some((urls?.join("\r\n") + "\r\n").into_bytes())
    }
    pub fn reading(&self) -> bool {
        self.base.join(".reading").exists()
    }
    pub fn cancelled(&self) -> bool {
        self.base.join(".cancelled").exists()
    }
    pub fn streamable(&self) -> bool {
        self.metadata_ready
    }
    pub fn progress(&self) -> &Progress {
        &self.progress
    }
    pub fn generation(&self) -> String {
        self.base
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }
    pub fn has_readers(&self) -> bool {
        fs::read_dir(&self.base).is_ok_and(|entries| {
            entries.flatten().any(|e| {
                let name = e.file_name();
                name.to_str()
                    .and_then(|s| s.strip_prefix(".reader-"))
                    .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            })
        })
    }
    pub fn size(&self, index: u32) -> Option<u64> {
        self.metadata_ready
            .then(|| self.manifest_entries.get(index as usize))
            .flatten()
            .filter(|(_, directory, _, _)| !directory)
            .map(|(_, _, size, _)| *size)
    }
    pub fn next(&mut self) -> Result<Option<(u32, u32, u64, u32)>, String> {
        if !self.metadata_ready {
            if let Some(remote) = self.pending.iter().find(|remote| !remote.confirmed_size) {
                return Ok(Some((remote.index, 1, 0, 8)));
            }
            if !self.metadata_only {
                reserve_cache(&self.base, self.progress.total)?;
            }
            // Publish immutable metadata after sizes are declared or queried.
            // Native copy jobs can stat an empty file without ever reading it.
            let manifest = crate::json::J::Array(
                self.manifest_entries
                    .iter()
                    .enumerate()
                    .map(|(index, (name, directory, size, modified))| {
                        crate::json::J::obj([
                            ("name", name.clone().into()),
                            ("directory", (*directory).into()),
                            ("size", size.to_string().into()),
                            ("index", (index as u32).to_string().into()),
                            ("mtime", modified.0.to_string().into()),
                            ("mtime_ns", modified.1.into()),
                        ])
                    })
                    .collect(),
            );
            fs::write(self.base.join(".manifest"), manifest.encode()).map_err(|e| e.to_string())?;
            self.metadata_ready = true;
        }
        if self.metadata_only {
            return Ok(None);
        }
        loop {
            if self.current.is_none() {
                let Some(remote) = self.pending.pop_front() else {
                    fs::write(self.base.join(".complete"), b"complete\n")
                        .map_err(|e| e.to_string())?;
                    self.complete = true;
                    return Ok(None);
                };
                let file = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&remote.path)
                    .map_err(|e| e.to_string())?;
                self.progress.name = remote
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                self.current = Some((remote, file, 0));
            }
            let (remote, _, offset) = self.current.as_ref().unwrap();
            if *offset == remote.size {
                if let Some((remote, file, _)) = self.current.take() {
                    self.progress.finished += 1;
                    file.sync_all().map_err(|e| e.to_string())?;
                    if file.metadata().map_err(|e| e.to_string())?.len() != remote.size {
                        return Err("Copied file size verification failed".into());
                    }
                }
                continue;
            }
            return Ok(Some((
                remote.index,
                2,
                *offset,
                (remote.size - *offset).min(BLOCK as u64) as u32,
            )));
        }
    }
    pub fn append(&mut self, bytes: &[u8]) -> Result<(), String> {
        if !self.metadata_ready {
            let remote = self
                .pending
                .iter_mut()
                .find(|remote| !remote.confirmed_size)
                .ok_or("Unexpected file size")?;
            let size =
                u64::from_le_bytes(bytes.try_into().map_err(|_| "Invalid file size response")?);
            if size > i64::MAX as u64 || (remote.declared_size && size != remote.size) {
                return Err("Copied file changed size or has inconsistent metadata".into());
            }
            if !self.metadata_only {
                reserve_cache(&self.base, size)?;
            }
            self.progress.total = self
                .progress
                .total
                .saturating_sub(remote.size)
                .saturating_add(size);
            remote.size = size;
            remote.confirmed_size = true;
            self.manifest_entries[remote.index as usize].2 = size;
            return Ok(());
        }
        let (remote, file, offset) = self.current.as_mut().ok_or("Unexpected file data")?;
        if bytes.is_empty() || bytes.len() as u64 > remote.size - *offset {
            return Err("Invalid file contents length".into());
        }
        file.write_all(bytes).map_err(|e| e.to_string())?;
        *offset += bytes.len() as u64;
        self.progress.received += bytes.len() as u64;
        Ok(())
    }
    pub fn uris(&self) -> Vec<u8> {
        if self.complete {
            (self.top.join("\r\n") + "\r\n").into_bytes()
        } else {
            Vec::new()
        }
    }
}
impl Drop for Incoming {
    fn drop(&mut self) {
        if !self.complete || self.metadata_only {
            let _ = fs::remove_dir_all(&self.base);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filetime_conversion_preserves_epoch_and_subseconds_without_overflow() {
        assert_eq!(filetime(0, 0), Some(116_444_736_000_000_000));
        assert_eq!(filetime(-1, 123_456_700), Some(116_444_735_991_234_567));
        assert_eq!(filetime(-11_644_473_600, 0), Some(0));
        assert_eq!(filetime(-11_644_473_601, 0), None);
        assert_eq!(filetime(i64::MAX, 0), None);
        assert_eq!(filetime(0, -1), None);
        assert_eq!(filetime(0, 1_000_000_000), None);
    }
    #[test]
    fn outgoing_files_and_folders_preserve_their_original_modification_times() {
        use std::time::{Duration, UNIX_EPOCH};
        let cache = Cache::at(&std::env::temp_dir()).unwrap();
        let folder = cache.0.join("timestamp-folder");
        fs::create_dir(&folder).unwrap();
        let path = folder.join("empty.txt");
        fs::write(&path, []).unwrap();
        let file_stamp = UNIX_EPOCH + Duration::new(946_684_800, 123_456_700);
        let folder_stamp = UNIX_EPOCH + Duration::new(1_577_836_800, 765_432_100);
        File::options().write(true).open(&path).unwrap()
            .set_times(fs::FileTimes::new().set_modified(file_stamp)).unwrap();
        File::open(&folder).unwrap()
            .set_times(fs::FileTimes::new().set_modified(folder_stamp)).unwrap();
        let mut outgoing = Outgoing::default();
        outgoing.prepare(crate::launch::file_url(&folder).as_bytes()).unwrap();
        let descriptors = outgoing.descriptors();
        let pinned = outgoing.pin().unwrap();
        assert_eq!(pinned.descriptors(), descriptors);
        for (descriptor, stamp) in descriptors[4..].chunks_exact(592).zip([folder_stamp, file_stamp]) {
            let flags = u32::from_le_bytes(descriptor[..4].try_into().unwrap());
            assert_ne!(flags & 0x20, 0);
            let expected = stamp.duration_since(UNIX_EPOCH).unwrap().as_nanos() / 100
                + 116_444_736_000_000_000;
            assert_eq!(u64::from_le_bytes(descriptor[56..64].try_into().unwrap()) as u128, expected);
        }
    }
    #[test]
    fn received_timestamps_reach_the_streaming_manifest_and_missing_dates_use_now() {
        let cache = Cache::at(&std::env::temp_dir()).unwrap();
        let path = cache.0.join("dated.txt");
        fs::write(&path, b"abc").unwrap();
        File::options().write(true).open(&path).unwrap().set_times(
            fs::FileTimes::new().set_modified(std::time::UNIX_EPOCH
                + std::time::Duration::new(946_684_800, 123_456_700))).unwrap();
        let mut outgoing = Outgoing::default();
        outgoing.prepare(crate::launch::file_url(&path).as_bytes()).unwrap();
        let mut descriptors = outgoing.descriptors();
        for supplied in [true, false] {
            if !supplied { descriptors[4..8].copy_from_slice(&0x44u32.to_le_bytes()); }
            let before = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
            let mut incoming = cache.begin_streaming(&descriptors).unwrap();
            incoming.next().unwrap();
            let manifest = crate::json::J::parse_file_metadata(&fs::read(incoming.base.join(".manifest")).unwrap()).unwrap();
            let entry = &manifest.arr()[0];
            let seconds = entry["mtime"].str().parse::<i64>().unwrap();
            if supplied {
                assert_eq!(seconds, 946_684_800);
                assert_eq!(entry["mtime_ns"].int(), 123_456_700);
            } else {
                assert!(seconds >= before as i64);
                assert_ne!(seconds, 0);
            }
        }
    }
    #[test]
    fn outgoing_nested_folders_exceed_former_host_entry_cap() {
        let cache = Cache::at(&std::env::temp_dir()).unwrap();
        let source = cache.0.join("folders");
        fs::create_dir(&source).unwrap();
        for index in 0..1_013 {
            fs::create_dir(source.join(format!("folder-{index}"))).unwrap();
        }
        let mut outgoing = Outgoing::default();
        outgoing.prepare(crate::launch::file_url(&source).as_bytes()).unwrap();
        assert_eq!(u32::from_le_bytes(outgoing.descriptors()[..4].try_into().unwrap()), 1_014);
    }
    #[test]
    fn large_selection_exceeds_former_count_and_descriptor_byte_caps() {
        let cache = Cache::at(&std::env::temp_dir()).unwrap();
        let count = 15_001u32;
        let mut descriptors = count.to_le_bytes().to_vec();
        for index in 0..count {
            let mut descriptor = [0u8; 592];
            descriptor[..4].copy_from_slice(&0x44u32.to_le_bytes());
            descriptor[68..72].copy_from_slice(&3u32.to_le_bytes());
            let name = format!("folder\\{}-{index}.txt", "a".repeat(100));
            for (offset, unit) in name.encode_utf16().enumerate() {
                descriptor[72 + offset * 2..74 + offset * 2]
                    .copy_from_slice(&unit.to_le_bytes());
            }
            descriptors.extend_from_slice(&descriptor);
        }
        assert!(descriptors.len() > 8 * 1024 * 1024);
        let mut incoming = cache.begin_streaming(&descriptors).unwrap();
        assert_eq!(incoming.next().unwrap(), None);
        assert!(incoming.streaming_uris(Path::new("/view")).is_some());
        assert_eq!(incoming.size(count - 1), Some(3));
        let manifest = fs::read(incoming.base.join(".manifest")).unwrap();
        assert!(manifest.len() > 1024 * 1024);
        assert_eq!(crate::json::J::parse_file_metadata(&manifest).unwrap().arr().len(), count as usize);
        descriptors.pop();
        assert!(cache.begin_streaming(&descriptors).is_err());
    }
    #[test]
    fn rejects_remote_and_invalid_urls() {
        assert!(decode_uri("file://attacker/x").is_err());
        assert!(decode_uri("file:///x%00y").is_err());
        assert!(decode_uri("file:///x%ZZ").is_err());
        assert_eq!(
            decode_uri("file:///tmp/a%20b").unwrap(),
            Path::new("/tmp/a b")
        );
    }
    #[test]
    fn descriptors_reject_traversal() {
        let mut b = vec![0; 596];
        b[..4].copy_from_slice(&1u32.to_le_bytes());
        for (i, c) in "..\\escape".encode_utf16().enumerate() {
            b[76 + i * 2..78 + i * 2].copy_from_slice(&c.to_le_bytes());
        }
        assert!(Incoming::begin_at(&b, Path::new("/tmp")).is_err());
    }
    #[test]
    fn cache_reclaims_dead_sessions_and_checks_disk_capacity() {
        let root = std::env::temp_dir().join(format!(
            "fnrdp-cache-test-{}",
            crate::crypto::hex(&crate::crypto::random::<8>().unwrap())
        ));
        fs::create_dir(&root).unwrap();
        let dead = root.join("clipboard-session-4294967295-0123456789abcdef");
        fs::create_dir(&dead).unwrap();
        fs::write(dead.join("partial"), b"abandoned").unwrap();
        let active = root.join(format!(
            "clipboard-session-{}-0123456789abcdef",
            std::process::id()
        ));
        fs::create_dir(&active).unwrap();
        let unrelated = root.join("keep-this");
        fs::create_dir(&unrelated).unwrap();
        let cache = Cache::at(&root).unwrap();
        assert!(!dead.exists());
        assert!(active.exists());
        assert!(unrelated.exists());
        assert!(reserve_cache(&cache.0, u64::MAX).is_err());
        drop(cache);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn arbitrary_files_are_published_only_when_complete_with_matching_size_and_sha256() {
        let cache = Cache::at(&std::env::temp_dir()).unwrap();
        let source = cache.0.join("zopier.exe");
        let bytes: Vec<u8> = (0..BLOCK + 119_980).map(|n| (n % 251) as u8).collect();
        fs::write(&source, &bytes).unwrap();
        let mut outgoing = Outgoing::default();
        outgoing
            .prepare(crate::launch::file_url(&source).as_bytes())
            .unwrap();
        let mut incoming = cache.begin(&outgoing.descriptors()).unwrap();
        assert!(incoming.uris().is_empty());
        while let Some((index, flags, offset, count)) = incoming.next().unwrap() {
            assert!(incoming.uris().is_empty());
            incoming
                .append(&outgoing.request(index, flags, offset, count).unwrap())
                .unwrap();
        }
        let destination = incoming.base.join("data/zopier.exe");
        assert_eq!(
            fs::metadata(&destination).unwrap().len(),
            bytes.len() as u64
        );
        assert_eq!(
            crate::crypto::sha256_reader(File::open(&source).unwrap()).unwrap(),
            crate::crypto::sha256_reader(File::open(&destination).unwrap()).unwrap()
        );
        assert!(!incoming.uris().is_empty());
    }
    #[test]
    fn streaming_uses_declared_sizes_and_queries_missing_or_empty_sizes() {
        let cache = Cache::at(&std::env::temp_dir()).unwrap();
        let mut outgoing = Outgoing::default();
        let mut urls = Vec::new();
        for index in 0..100 {
            let source = cache.0.join(format!("file-{index}.bin"));
            fs::write(&source, b"contents").unwrap();
            urls.push(crate::launch::file_url(&source));
        }
        outgoing.prepare(urls.join("\r\n").as_bytes()).unwrap();
        let descriptors = outgoing.descriptors();
        let mut incoming = cache.begin_streaming(&descriptors).unwrap();
        assert_eq!(incoming.next().unwrap(), None);
        assert!(incoming.streaming_uris(Path::new("/view")).is_some());
        assert_eq!(incoming.size(99), Some(8));

        let mut descriptors = descriptors;
        // Only entry 17 omits FD_FILESIZE; entry 42 declares an empty file.
        let offset = 4 + 17 * 592;
        descriptors[offset..offset + 4].copy_from_slice(&4u32.to_le_bytes());
        let offset = 4 + 42 * 592;
        descriptors[offset + 64..offset + 72].fill(0);
        let mut incoming = cache.begin_streaming(&descriptors).unwrap();
        assert_eq!(incoming.next().unwrap(), Some((17, 1, 0, 8)));
        assert!(incoming.streaming_uris(Path::new("/view")).is_none());
        incoming.append(&8u64.to_le_bytes()).unwrap();
        assert_eq!(incoming.next().unwrap(), Some((42, 1, 0, 8)));
        assert!(incoming.append(&8u64.to_le_bytes()).is_err());

        let mut incoming = cache.begin_streaming(&descriptors).unwrap();
        incoming.append(&8u64.to_le_bytes()).unwrap();
        incoming.append(&0u64.to_le_bytes()).unwrap();
        assert_eq!(incoming.next().unwrap(), None);
        assert_eq!(incoming.size(42), Some(0));
        assert!(incoming.streaming_uris(Path::new("/view")).is_some());
    }
    #[test]
    fn partial_files_and_inconsistent_size_responses_are_never_published() {
        let cache = Cache::at(&std::env::temp_dir()).unwrap();
        let source = cache.0.join("large.7z");
        File::create(&source)
            .unwrap()
            .set_len(200 * 1024 * 1024)
            .unwrap();
        let mut outgoing = Outgoing::default();
        outgoing
            .prepare(crate::launch::file_url(&source).as_bytes())
            .unwrap();
        let descriptors = outgoing.descriptors();
        let mut incoming = cache.begin(&descriptors).unwrap();
        assert_eq!(incoming.next().unwrap(), Some((0, 1, 0, 8)));
        assert!(incoming.append(&119_980u64.to_le_bytes()).is_err());
        assert!(incoming.uris().is_empty());
        let failed = incoming.base.clone();
        drop(incoming);
        assert!(!failed.exists());
        let mut incoming = cache.begin(&descriptors).unwrap();
        incoming.next().unwrap();
        incoming
            .append(&(200 * 1024 * 1024u64).to_le_bytes())
            .unwrap();
        incoming.next().unwrap();
        incoming.append(&vec![0; 119_980]).unwrap();
        assert!(incoming.append(&[]).is_err());
        assert!(incoming.uris().is_empty());
        let partial = incoming.base.clone();
        drop(incoming);
        assert!(!partial.exists());
    }
    #[test]
    fn missing_descriptor_size_is_obtained_from_the_source_including_empty_files() {
        let cache = Cache::at(&std::env::temp_dir()).unwrap();
        for bytes in [b"arbitrary bytes".as_slice(), b"".as_slice()] {
            let source = cache.0.join("opaque.data");
            fs::write(&source, bytes).unwrap();
            let mut outgoing = Outgoing::default();
            outgoing
                .prepare(crate::launch::file_url(&source).as_bytes())
                .unwrap();
            let mut descriptors = outgoing.descriptors();
            descriptors[4..8].copy_from_slice(&4u32.to_le_bytes());
            descriptors[68..76].fill(0);
            let mut incoming = cache.begin(&descriptors).unwrap();
            while let Some((index, flags, offset, count)) = incoming.next().unwrap() {
                incoming
                    .append(&outgoing.request(index, flags, offset, count).unwrap())
                    .unwrap();
            }
            assert_eq!(
                fs::read(incoming.base.join("data/opaque.data")).unwrap(),
                bytes
            );
        }
    }
    #[test]
    fn false_empty_descriptor_cannot_publish_an_empty_native_file() {
        let cache = Cache::at(&std::env::temp_dir()).unwrap();
        let source = cache.0.join("not-empty.exe");
        fs::write(&source, b"real executable contents").unwrap();
        let mut outgoing = Outgoing::default();
        outgoing
            .prepare(crate::launch::file_url(&source).as_bytes())
            .unwrap();
        let mut descriptors = outgoing.descriptors();
        descriptors[68..76].fill(0);
        let mut incoming = cache.begin(&descriptors).unwrap();
        assert!(incoming.streaming_uris(Path::new("/view")).is_none());
        assert!(!incoming.base.join(".manifest").exists());
        assert_eq!(incoming.next().unwrap(), Some((0, 1, 0, 8)));
        assert!(
            incoming
                .append(&outgoing.request(0, 1, 0, 8).unwrap())
                .is_err()
        );
        assert!(incoming.streaming_uris(Path::new("/view")).is_none());
        assert!(incoming.uris().is_empty());
        assert!(!incoming.base.join("data/not-empty.exe").exists());
    }
    #[test]
    fn verifies_every_group_size_before_publishing_or_requesting_contents() {
        let cache = Cache::at(&std::env::temp_dir()).unwrap();
        let full = cache.0.join("first.bin");
        let empty = cache.0.join("empty.bin");
        fs::write(&full, b"contents").unwrap();
        fs::write(&empty, b"").unwrap();
        let mut outgoing = Outgoing::default();
        outgoing
            .prepare(
                format!(
                    "{}\r\n{}",
                    crate::launch::file_url(&full),
                    crate::launch::file_url(&empty)
                )
                .as_bytes(),
            )
            .unwrap();
        let mut incoming = cache.begin(&outgoing.descriptors()).unwrap();
        for index in 0..2 {
            assert!(incoming.streaming_uris(Path::new("/view")).is_none());
            assert_eq!(incoming.next().unwrap(), Some((index, 1, 0, 8)));
            incoming
                .append(&outgoing.request(index, 1, 0, 8).unwrap())
                .unwrap();
        }
        assert_eq!(incoming.next().unwrap(), Some((0, 2, 0, 8)));
        assert!(incoming.streaming_uris(Path::new("/view")).is_some());
        incoming.append(b"contents").unwrap();
        assert_eq!(incoming.next().unwrap(), None);
        assert_eq!(
            fs::metadata(incoming.base.join("data/empty.bin"))
                .unwrap()
                .len(),
            0
        );
    }
    #[test]
    fn huge_files_stream_and_pinned_handles_survive_rename() {
        let cache = Cache::at(&std::env::temp_dir()).unwrap();
        let source = cache.0.join("huge.bin");
        let size = (5u64 << 30) + 17;
        let mut f = File::create(&source).unwrap();
        f.set_len(size).unwrap();
        f.seek(SeekFrom::Start((1u64 << 32) - 2)).unwrap();
        f.write_all(b"boundary").unwrap();
        let mut outgoing = Outgoing::default();
        outgoing
            .prepare(crate::launch::file_url(&source).as_bytes())
            .unwrap();
        let mut pinned = outgoing.pin().unwrap();
        fs::rename(&source, cache.0.join("renamed.bin")).unwrap();
        outgoing = Outgoing::default();
        assert!(!outgoing.available());
        assert_eq!(pinned.request(0, 1, 0, 8).unwrap(), size.to_le_bytes());
        assert_eq!(
            pinned.request(0, 2, (1u64 << 32) - 2, 8).unwrap(),
            b"boundary"
        );
        let mut incoming = cache.begin(&pinned.descriptors()).unwrap();
        assert_eq!(incoming.next().unwrap(), Some((0, 1, 0, 8)));
        incoming.append(&size.to_le_bytes()).unwrap();
        assert_eq!(incoming.next().unwrap(), Some((0, 2, 0, BLOCK as u32)));
        let (_, file, offset) = incoming.current.as_mut().unwrap();
        *offset = (1u64 << 32) + 7;
        file.seek(SeekFrom::Start(*offset)).unwrap();
        incoming.append(b"last").unwrap();
        assert_eq!(incoming.next().unwrap().unwrap().2, (1u64 << 32) + 11);
        let partial = incoming.base.clone();
        drop(incoming);
        assert!(!partial.exists());
        let folder = cache.0.clone();
        drop(cache);
        assert!(!folder.exists());
    }
}
