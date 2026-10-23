//! Private, atomic XDG storage; paths are supplied by the platform adapter.
use crate::crypto;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
pub fn read(path: &Path, maximum: u64) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > maximum {
        return Err("The file is too large.".into());
    }
    let mut bytes = Vec::new();
    file.take(maximum + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > maximum {
        return Err("The file is too large.".into());
    }
    Ok(bytes)
}
pub fn atomic_write(path: &Path, bytes: &[u8], private_directory: bool) -> Result<(), String> {
    let parent = path.parent().ok_or("Invalid storage path.")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    if private_directory {
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    let temp = parent.join(format!(
        ".fnrdp-{}-{}.tmp",
        std::process::id(),
        crypto::hex(&crypto::random::<8>()?)
    ));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        file.write_all(bytes)
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        fs::rename(&temp, path).map_err(|e| e.to_string())?;
        fs::File::open(parent)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}
pub struct Lock {
    path: PathBuf,
    _guard: fs::File,
}
#[cfg(target_os = "linux")]
fn process_scope() -> Option<(String, String)> {
    Some((
        fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .ok()?
            .trim()
            .into(),
        fs::read_link("/proc/self/ns/pid")
            .ok()?
            .to_string_lossy()
            .into_owned(),
    ))
}
#[cfg(not(target_os = "linux"))]
fn process_scope() -> Option<(String, String)> {
    None
}
fn process_start(pid: u32) -> Option<String> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    Some(stat.rsplit_once(')')?.1.split_whitespace().nth(19)?.into())
}
impl Lock {
    pub fn acquire(path: &Path) -> Result<Self, String> {
        use std::os::fd::AsRawFd;
        unsafe extern "C" {
            fn flock(fd: i32, operation: i32) -> i32;
            fn gethostname(name: *mut std::ffi::c_char, length: usize) -> i32;
        }
        let busy = "Another FNRDP instance is updating the vault. Try again.";
        let mut name = path.as_os_str().to_owned();
        name.push(".lock");
        let path = PathBuf::from(name);
        // A kernel-held guard serializes recovery even after crashes. Legacy Qt
        // clients still see the same create-new lock and active PID/hostname.
        let guard = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(path.with_extension("lock.guard"))
            .map_err(|_| busy)?;
        if unsafe { flock(guard.as_raw_fd(), 2 | 4) } != 0 {
            return Err(busy.into());
        }
        let scope = process_scope();
        if let (Ok(old), Some((boot, ns))) = (read(&path, 4096), &scope) {
            let text = String::from_utf8_lossy(&old);
            let lines: Vec<_> = text.lines().collect();
            if lines.len() >= 7 && lines[3] == "FNRDPv2" && lines[4] == boot && lines[5] == ns {
                if let Ok(pid) = lines[0].parse::<u32>() {
                    // Match boot and PID namespace first; never interpret a host
                    // PID from another sandbox as a stale lock in this namespace.
                    if process_start(pid).as_deref() != Some(lines[6])
                        && process_start(std::process::id()).is_some()
                    {
                        fs::remove_file(&path).map_err(|_| busy)?;
                    }
                }
            }
        }
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .map_err(|_| busy)?;
        let lock = Self {
            path,
            _guard: guard,
        };
        let mut hostname = [0u8; 256];
        let host = if unsafe { gethostname(hostname.as_mut_ptr().cast(), hostname.len() - 1) } == 0
        {
            String::from_utf8_lossy(
                &hostname[..hostname.iter().position(|v| *v == 0).unwrap_or(255)],
            )
            .into_owned()
        } else {
            String::new()
        };
        let (boot, ns) = scope.unwrap_or_default();
        writeln!(
            file,
            "{}\nfnrdp\n{}\nFNRDPv2\n{}\n{}\n{}",
            std::process::id(),
            host,
            boot,
            ns,
            process_start(std::process::id()).unwrap_or_default()
        )
        .map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        Ok(lock)
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        use std::os::fd::AsRawFd;
        unsafe extern "C" {
            fn flock(fd: i32, operation: i32) -> i32;
        }
        // A concurrently spawned helper can briefly inherit the open file
        // description. Release ownership now, rather than waiting for its exec.
        unsafe {
            flock(self._guard.as_raw_fd(), 8);
        } // LOCK_UN.
    }
}
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    #[test]
    fn releasing_a_lock_does_not_wait_for_an_inherited_helper_descriptor() {
        use std::os::{fd::AsRawFd, unix::net::UnixStream};
        unsafe extern "C" {
            fn fork() -> i32;
            fn read(fd: i32, out: *mut std::ffi::c_void, size: usize) -> isize;
            fn waitpid(pid: i32, status: *mut i32, options: i32) -> i32;
            fn _exit(code: i32) -> !;
        }
        let dir = std::env::temp_dir().join(format!(
            "fnrdp-inherited-lock-{}",
            crypto::hex(&crypto::random::<8>().unwrap())
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("vault");
        let lock = Lock::acquire(&path).unwrap();
        let (mut parent, child) = UnixStream::pair().unwrap();
        let fd = child.as_raw_fd();
        let pid = unsafe { fork() };
        assert!(pid >= 0);
        if pid == 0 {
            // Only async-signal-safe calls in a multithreaded fork child.
            let mut byte = 0u8;
            unsafe {
                read(fd, (&mut byte as *mut u8).cast(), 1);
                _exit(0);
            }
        }
        drop(child);
        drop(lock);
        let next = Lock::acquire(&path);
        parent.write_all(&[1]).unwrap();
        let mut status = 0;
        assert_eq!(unsafe { waitpid(pid, &mut status, 0) }, pid);
        assert_eq!(status, 0);
        assert!(
            next.is_ok(),
            "A helper must not retain its parent's released vault lock"
        );
        drop(next);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn active_and_crashed_locks() {
        let dir = std::env::temp_dir().join(format!(
            "fnrdp-lock-test-{}",
            crypto::hex(&crypto::random::<8>().unwrap())
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("vault");
        let active = Lock::acquire(&path).unwrap();
        assert!(Lock::acquire(&path).is_err());
        drop(active);
        let (boot, ns) = process_scope().unwrap();
        fs::write(
            dir.join("vault.lock"),
            format!("4294967295\nfnrdp\nunused\nFNRDPv2\n{boot}\n{ns}\n0\n"),
        )
        .unwrap();
        assert!(Lock::acquire(&path).is_ok());
        fs::remove_dir_all(dir).unwrap();
    }
}
