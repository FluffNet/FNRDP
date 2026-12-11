//! Private, atomic XDG storage; paths are supplied by the platform adapter.
use crate::crypto;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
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
fn valid_boot_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
fn hostname() -> String {
    unsafe extern "C" {
        fn gethostname(name: *mut std::ffi::c_char, length: usize) -> i32;
    }
    let mut bytes = [0u8; 256];
    if unsafe { gethostname(bytes.as_mut_ptr().cast(), bytes.len() - 1) } != 0 {
        return String::new();
    }
    String::from_utf8_lossy(&bytes[..bytes.iter().position(|v| *v == 0).unwrap_or(255)])
        .into_owned()
}
#[derive(Debug)]
enum LockError {
    Busy,
    Io(String),
}
impl Lock {
    pub fn acquire(path: &Path) -> Result<Self, String> {
        Self::acquire_wait(path, "vault", Duration::ZERO)
    }
    /// Settings writers are short-lived but may overlap a disconnect or KCM.
    /// Retry only contention, with a hard bound; vault revisions still reject
    /// conflicting contents after taking the lock.
    pub fn acquire_wait(path: &Path, resource: &str, timeout: Duration) -> Result<Self, String> {
        let deadline = Instant::now() + timeout;
        loop {
            match Self::try_acquire(path) {
                Ok(lock) => return Ok(lock),
                Err(LockError::Io(error)) => return Err(error),
                Err(LockError::Busy) if Instant::now() < deadline => {
                    std::thread::sleep(
                        Duration::from_millis(5)
                            .min(deadline.saturating_duration_since(Instant::now())),
                    );
                }
                Err(LockError::Busy) => {
                    return Err(format!(
                        "Another FNRDP instance is updating the {resource}. Try again."
                    ));
                }
            }
        }
    }
    fn try_acquire(path: &Path) -> Result<Self, LockError> {
        use std::os::fd::AsRawFd;
        unsafe extern "C" {
            fn flock(fd: i32, operation: i32) -> i32;
        }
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
            .map_err(|e| LockError::Io(e.to_string()))?;
        if unsafe { flock(guard.as_raw_fd(), 2 | 4) } != 0 {
            return if std::io::Error::last_os_error().kind() == std::io::ErrorKind::WouldBlock {
                Err(LockError::Busy)
            } else {
                Err(LockError::Io(std::io::Error::last_os_error().to_string()))
            };
        }
        let scope = process_scope();
        if let (Ok(old), Some((boot, ns))) = (read(&path, 4096), &scope) {
            let text = String::from_utf8_lossy(&old);
            let lines: Vec<_> = text.lines().collect();
            if lines.len() >= 7 && lines[3] == "FNRDPv2" {
                // The kernel guard excludes current writers. A recorded owner
                // from an earlier boot on this host cannot still be alive.
                // Shared homes from another host/namespace remain conservative.
                let previous_boot = lines[4] != boot
                    && valid_boot_id(lines[4])
                    && lines[2] == hostname()
                    && !lines[2].is_empty();
                let exited = lines[4] == boot
                    && lines[5] == ns
                    && lines[0].parse::<u32>().is_ok_and(|pid| {
                        process_start(pid).as_deref() != Some(lines[6])
                            && process_start(std::process::id()).is_some()
                    });
                if previous_boot || exited {
                    fs::remove_file(&path).map_err(|e| LockError::Io(e.to_string()))?;
                }
            }
        }
        let (boot, ns) = scope.unwrap_or_default();
        let record = format!(
            "{}\nfnrdp\n{}\nFNRDPv2\n{}\n{}\n{}\n",
            std::process::id(),
            hostname(),
            boot,
            ns,
            process_start(std::process::id()).unwrap_or_default()
        );
        // Publish the complete legacy-compatible marker in one operation. A
        // kill between create and write must never leave an empty, unrecoverable
        // lock file that survives reboot. hard_link preserves create-new safety.
        let temp = path.with_extension(format!(
            "lock.create-{}-{}",
            std::process::id(),
            crypto::hex(&crypto::random::<8>().map_err(LockError::Io)?)
        ));
        let published = (|| {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temp)
                .map_err(|e| LockError::Io(e.to_string()))?;
            file.write_all(record.as_bytes())
                .and_then(|_| file.sync_all())
                .map_err(|e| LockError::Io(e.to_string()))?;
            fs::hard_link(&temp, &path).map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    LockError::Busy
                } else {
                    LockError::Io(e.to_string())
                }
            })
        })();
        let _ = fs::remove_file(temp);
        published?;
        Ok(Self {
            path,
            _guard: guard,
        })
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
    fn prior_boot_is_recovered_without_touching_foreign_host_or_namespace_locks() {
        let dir = std::env::temp_dir().join(format!(
            "fnrdp-reboot-lock-{}",
            crypto::hex(&crypto::random::<8>().unwrap())
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("vault");
        let (boot, ns) = process_scope().unwrap();
        let old_boot = if boot.starts_with('0') {
            "10000000-0000-0000-0000-000000000000"
        } else {
            "00000000-0000-0000-0000-000000000000"
        };
        let marker = dir.join("vault.lock");
        fs::write(
            &marker,
            format!(
                "{}\nfnrdp\n{}\nFNRDPv2\n{old_boot}\n{ns}\n0\n",
                std::process::id(),
                hostname()
            ),
        )
        .unwrap();
        drop(Lock::acquire(&path).unwrap());
        let foreign = format!("123\nfnrdp\nother-host\nFNRDPv2\n{old_boot}\n{ns}\n0\n");
        fs::write(&marker, &foreign).unwrap();
        assert!(Lock::acquire(&path).is_err());
        assert_eq!(fs::read_to_string(&marker).unwrap(), foreign);
        let foreign = format!(
            "123\nfnrdp\n{}\nFNRDPv2\n{boot}\nother-namespace\n0\n",
            hostname()
        );
        fs::write(&marker, &foreign).unwrap();
        assert!(Lock::acquire(&path).is_err());
        assert_eq!(fs::read_to_string(&marker).unwrap(), foreign);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn killed_writer_is_recovered_without_losing_saved_contents() {
        const CHILD_PATH: &str = "FNRDP_QA_KILLED_LOCK";
        if let Some(path) = std::env::var_os(CHILD_PATH) {
            let path = PathBuf::from(path);
            let _held = Lock::acquire(&path).unwrap();
            fs::write(path.with_extension("ready"), b"ready").unwrap();
            loop {
                std::thread::park();
            }
        }
        let dir = std::env::temp_dir().join(format!(
            "fnrdp-killed-lock-{}",
            crypto::hex(&crypto::random::<8>().unwrap())
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("preferences");
        atomic_write(&path, b"saved contents", false).unwrap();
        for _ in 0..12 {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "storage::tests::killed_writer_is_recovered_without_losing_saved_contents",
                ])
                .env(CHILD_PATH, &path)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap();
            let started = Instant::now();
            while !path.with_extension("ready").exists() {
                if started.elapsed() > Duration::from_secs(3) {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("Lock holder did not become ready");
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(Lock::acquire(&path).is_err());
            child.kill().unwrap();
            child.wait().unwrap();
            drop(Lock::acquire(&path).unwrap());
            assert_eq!(read(&path, 64).unwrap(), b"saved contents");
            assert!(!path.with_extension("lock").exists());
            fs::remove_file(path.with_extension("ready")).unwrap();
        }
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
