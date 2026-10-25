//! Private, per-reader payload storage. The unsandboxed user helper grants the
//! host only a file descriptor for this payload, never write access to HOME.
use super::auth;
use crate::rdp::abi::{HostControlHeader, HostIovec, HostMessageHeader};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
            net::UnixDatagram,
        },
    },
    path::{Path, PathBuf},
};
const MARKER: &[u8] = b"FNRDP private transfer v1\n";
unsafe extern "C" {
    fn flock(fd: i32, operation: i32) -> i32;
    fn sendmsg(fd: i32, message: *const HostMessageHeader, flags: i32) -> isize;
    fn recvmsg(fd: i32, message: *mut HostMessageHeader, flags: i32) -> isize;
}
fn owned_directory(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_dir() && m.uid() == auth::uid() && m.mode() & 0o077 == 0)
}
fn stage_name(name: &str) -> bool {
    name.strip_prefix(".fnrdp-transfer-")
        .and_then(|s| s.split_once('-'))
        .is_some_and(|(pid, nonce)| {
            pid.parse::<u32>().is_ok_and(|n| n > 0)
                && nonce.len() == 32
                && nonce.bytes().all(|b| b.is_ascii_hexdigit())
        })
}
pub fn home() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").ok_or("Missing home directory")?;
    let path = fs::canonicalize(home).map_err(|e| e.to_string())?;
    if !path.is_absolute()
        || !fs::metadata(&path).is_ok_and(|m| m.is_dir() && m.uid() == auth::uid())
    {
        return Err("Clipboard transfer home belongs to another account".into());
    }
    Ok(path)
}
/// Only our marked, user-owned directories are eligible. A lock protects a
/// still-closing helper; a new connection never deletes a live reader's data.
pub fn reclaim(home: &Path) -> io::Result<()> {
    for entry in fs::read_dir(home)? {
        let entry = entry?;
        if !entry.file_name().to_str().is_some_and(stage_name) || !owned_directory(&entry.path()) {
            continue;
        }
        let marker = entry.path().join(".fnrdp-transfer");
        let creator_dead = entry
            .file_name()
            .to_str()
            .and_then(|s| s.strip_prefix(".fnrdp-transfer-"))
            .and_then(|s| s.split_once('-'))
            .is_some_and(|(pid, _)| !Path::new("/proc").join(pid).exists());
        let Ok(mut lock) = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(0x20000)
            .open(&marker)
        else {
            if creator_dead && !marker.try_exists()? {
                fs::remove_dir_all(entry.path())?;
            }
            continue;
        };
        if !lock.metadata().is_ok_and(|m| {
            m.is_file()
                && m.uid() == auth::uid()
                && m.mode() & 0o077 == 0
                && m.len() <= MARKER.len() as u64
        }) {
            continue;
        }
        let mut signature = Vec::new();
        lock.read_to_end(&mut signature)?;
        if (signature == MARKER || creator_dead && MARKER.starts_with(&signature))
            && unsafe { flock(lock.as_raw_fd(), 2 | 4) } == 0
        {
            fs::remove_dir_all(entry.path())?;
        }
    }
    Ok(())
}
pub struct Stage {
    path: PathBuf,
    _lock: File,
    pub file: File,
}
impl Stage {
    pub fn new(home: &Path, size: u64) -> Result<Self, String> {
        super::files::reserve_cache(home, size)?;
        let path = home.join(format!(
            ".fnrdp-transfer-{}-{}",
            std::process::id(),
            crate::crypto::hex(&crate::crypto::random::<16>()?)
        ));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|e| e.to_string())?;
        let result = (|| {
            let mut lock = OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path.join(".fnrdp-transfer"))?;
            if unsafe { flock(lock.as_raw_fd(), 2 | 4) } != 0 {
                return Err(io::Error::last_os_error());
            }
            lock.write_all(MARKER)?;
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path.join("content"))?;
            Ok(Self {
                path: path.clone(),
                _lock: lock,
                file,
            })
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(path);
        }
        result.map_err(|e: io::Error| e.to_string())
    }
}
pub struct SessionLease(File);
impl SessionLease {
    pub fn new() -> Result<Self, String> {
        let runtime =
            std::env::var_os("XDG_RUNTIME_DIR").ok_or("Missing user runtime directory")?;
        let runtime = PathBuf::from(runtime);
        if !owned_directory(&runtime) {
            return Err("Invalid user runtime directory".into());
        }
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(0x20000)
            .open(runtime.join("fnrdp-transfers.lock"))
            .map_err(|e| e.to_string())?;
        if !file.metadata().is_ok_and(|m| {
            m.is_file() && m.uid() == auth::uid() && m.nlink() == 1 && m.mode() & 0o077 == 0
        }) {
            return Err("Invalid transfer session lock".into());
        }
        let started = std::time::Instant::now();
        loop {
            if unsafe { flock(file.as_raw_fd(), 2 | 4) } == 0 {
                return Ok(Self(file));
            }
            if started.elapsed() > std::time::Duration::from_secs(2) {
                return Err("Previous clipboard transfer session has not stopped".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
impl Drop for SessionLease {
    fn drop(&mut self) {
        let _ = unsafe { flock(self.0.as_raw_fd(), 8) };
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
fn aligned(size: usize) -> usize {
    size.next_multiple_of(std::mem::size_of::<usize>())
}
pub fn send_file(socket: &UnixDatagram, bytes: &[u8], file: &File) -> io::Result<()> {
    let mut buffer = [0usize; 8];
    let header_size = aligned(std::mem::size_of::<HostControlHeader>());
    let mut vector: HostIovec = unsafe { std::mem::zeroed() };
    vector.iov_base = bytes.as_ptr().cast_mut().cast();
    vector.iov_len = bytes.len();
    let mut header: HostMessageHeader = unsafe { std::mem::zeroed() };
    header.msg_iov = &mut vector;
    header.msg_iovlen = 1;
    header.msg_control = buffer.as_mut_ptr().cast();
    header.msg_controllen = header_size + aligned(4);
    unsafe {
        let control = header.msg_control.cast::<HostControlHeader>();
        (*control).cmsg_len = header_size + 4;
        (*control).cmsg_level = 1;
        (*control).cmsg_type = 1;
        std::ptr::write(
            header
                .msg_control
                .cast::<u8>()
                .add(header_size)
                .cast::<i32>(),
            file.as_raw_fd(),
        );
        if sendmsg(socket.as_raw_fd(), &header, 0x4000) != bytes.len() as isize {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}
pub fn receive_file(socket: &UnixDatagram) -> io::Result<Option<(Vec<u8>, File)>> {
    let mut bytes = [0u8; 1024];
    let mut buffer = [0usize; 8];
    let mut vector: HostIovec = unsafe { std::mem::zeroed() };
    vector.iov_base = bytes.as_mut_ptr().cast();
    vector.iov_len = bytes.len();
    let mut header: HostMessageHeader = unsafe { std::mem::zeroed() };
    header.msg_iov = &mut vector;
    header.msg_iovlen = 1;
    header.msg_control = buffer.as_mut_ptr().cast();
    header.msg_controllen = std::mem::size_of_val(&buffer);
    let count = unsafe { recvmsg(socket.as_raw_fd(), &mut header, 0x40000000) };
    if count < 0 {
        let error = io::Error::last_os_error();
        return if error.kind() == io::ErrorKind::WouldBlock {
            Ok(None)
        } else {
            Err(error)
        };
    }
    let mut files = Vec::new();
    let header_size = aligned(std::mem::size_of::<HostControlHeader>());
    let mut position = 0;
    while position + header_size <= header.msg_controllen {
        let control = unsafe {
            &*header
                .msg_control
                .cast::<u8>()
                .add(position)
                .cast::<HostControlHeader>()
        };
        if control.cmsg_len < header_size || control.cmsg_len > header.msg_controllen - position {
            break;
        }
        if control.cmsg_level == 1 && control.cmsg_type == 1 {
            for offset in (header_size..control.cmsg_len).step_by(4) {
                if offset + 4 <= control.cmsg_len {
                    let fd = unsafe {
                        std::ptr::read_unaligned(
                            header
                                .msg_control
                                .cast::<u8>()
                                .add(position + offset)
                                .cast::<i32>(),
                        )
                    };
                    if fd >= 0 {
                        files.push(unsafe { File::from_raw_fd(fd) });
                    }
                }
            }
        }
        position += aligned(control.cmsg_len);
    }
    if header.msg_flags & (8 | 32) != 0 || files.len() != 1 || count == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid clipboard file capability",
        ));
    }
    let file = files.pop().unwrap();
    if !file.metadata().is_ok_and(|m| {
        m.is_file() && m.uid() == auth::uid() && m.mode() & 0o077 == 0 && m.nlink() == 1
    }) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Clipboard file belongs to another account",
        ));
    }
    Ok(Some((bytes[..count as usize].to_vec(), file)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fresh_session_reclaims_abandoned_payloads_but_not_live_or_unrelated_paths() {
        let home = std::env::temp_dir().join(format!(
            "fnrdp-stage-test-{}",
            crate::crypto::hex(&crate::crypto::random::<8>().unwrap())
        ));
        fs::create_dir(&home).unwrap();
        let live = Stage::new(&home, 0).unwrap();
        let dead = Stage::new(&home, 0).unwrap();
        let dead_path = dead.path.clone();
        // Simulate process death: leave the directory after releasing its lock.
        assert_eq!(unsafe { flock(dead._lock.as_raw_fd(), 8) }, 0);
        let unrelated = home.join(".fnrdp-transfer-not-ours");
        fs::create_dir(&unrelated).unwrap();
        let link = home.join(".fnrdp-transfer-99-0123456789abcdef0123456789abcdef");
        std::os::unix::fs::symlink(&unrelated, &link).unwrap();
        reclaim(&home).unwrap();
        assert!(!dead_path.exists());
        assert!(live.path.exists());
        assert!(unrelated.exists());
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        let live_path = live.path.clone();
        drop(live);
        assert!(!live_path.exists());
        fs::remove_dir_all(home).unwrap();
    }
    #[test]
    fn payload_capability_is_cloned_without_exposing_the_home_directory() {
        let home = std::env::temp_dir().join(format!(
            "fnrdp-fd-test-{}",
            crate::crypto::hex(&crate::crypto::random::<8>().unwrap())
        ));
        fs::create_dir(&home).unwrap();
        let stage = Stage::new(&home, 0).unwrap();
        let (a, b) = UnixDatagram::pair().unwrap();
        send_file(&a, b"generation", &stage.file).unwrap();
        let (message, mut file) = receive_file(&b).unwrap().unwrap();
        assert_eq!(message, b"generation");
        file.write_all(b"verified bytes").unwrap();
        assert_eq!(
            fs::read(stage.path.join("content")).unwrap(),
            b"verified bytes"
        );
        assert_eq!(fs::metadata(&stage.path).unwrap().mode() & 0o777, 0o700);
        drop(stage);
        assert_eq!(file.metadata().unwrap().nlink(), 0);
        fs::remove_dir_all(home).unwrap();
    }
}
