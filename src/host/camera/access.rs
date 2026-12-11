//! Authenticated native-camera access while logind keeps the greeter on seat0.
//! Journal only temporary per-user ACLs. Do not change groups, device ownership,
//! other users' permissions, or the native camera's identity/default selection.
use crate::json::J;
use std::{
    fs::{self, OpenOptions},
    io::{BufRead, BufReader},
    os::{
        fd::AsRawFd,
        unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
};
#[derive(Default)]
pub(crate) struct AccessState {
    users: usize,
    grant: Option<Grant>,
    watcher: Option<Child>,
}
pub(crate) struct Lease(Arc<Mutex<AccessState>>);
fn stop_watcher(state: &mut AccessState) {
    if let Some(mut child) = state.watcher.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}
impl Lease {
    pub(crate) fn acquire(
        shared: Arc<Mutex<AccessState>>,
        user: &str,
        uid: u32,
    ) -> Result<Self, String> {
        let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
        if state.users == 0 {
            let mut watcher = Command::new("/usr/bin/udevadm")
                .args([
                    "monitor",
                    "--udev",
                    "--subsystem-match=video4linux",
                    "--property",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?;
            let stdout = watcher
                .stdout
                .take()
                .ok_or("Camera event monitor unavailable")?;
            state.watcher = Some(watcher);
            let mut grant = Grant {
                user: user.into(),
                uid,
                entries: vec![],
            };
            if let Err(error) = grant.refresh() {
                stop_watcher(&mut state);
                return Err(error);
            }
            state.grant = Some(grant);
            let weak = Arc::downgrade(&shared);
            std::thread::spawn(move || {
                // Blocking udev notifications, no inventory timer or idle polling. Killing
                // the child on the last lease closes this pipe and ends the reader.
                for line in BufReader::new(stdout).split(b'\n').map_while(Result::ok) {
                    if !matches!(
                        line.as_slice(),
                        b"ACTION=add" | b"ACTION=change" | b"ACTION=remove"
                    ) {
                        continue;
                    }
                    let Some(shared) = weak.upgrade() else {
                        break;
                    };
                    let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
                    if state.users == 0 {
                        break;
                    }
                    if let Some(grant) = &mut state.grant {
                        if let Err(error) = grant.refresh() {
                            eprintln!("Native camera hotplug: {error}");
                        }
                    }
                }
            });
        }
        state.users += 1;
        drop(state);
        Ok(Self(shared))
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.users -= 1;
        if s.users == 0 {
            stop_watcher(&mut s);
            s.grant.take();
        }
    }
}
fn name_valid(name: &str) -> bool {
    name.strip_prefix("video")
        .is_some_and(|n| !n.is_empty() && n.len() <= 6 && n.bytes().all(|b| b.is_ascii_digit()))
}
fn device_valid(path: &Path, identity: Option<(u64, u64)>) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| {
        m.uid() == 0
            && m.file_type().is_char_device()
            && ((m.rdev() >> 8) & 0xfff) == 81
            && identity.is_none_or(|(dev, ino)| m.rdev() == dev && m.ino() == ino)
    })
}
fn capture_only_capabilities(bits: u32) -> bool {
    // Camera capture (single/multiplane), excluding output and codec/M2M nodes.
    bits & 0x1001 != 0 && bits & 0xe002 == 0
}
fn capture_device(path: &Path) -> bool {
    // v4l2_capability is a public fixed-size ioctl record, independent of pointer
    // width. QUERYCAP never starts capture or changes a device's format.
    #[repr(C)]
    struct Caps {
        driver: [u8; 16],
        card: [u8; 32],
        bus: [u8; 32],
        version: u32,
        caps: u32,
        device_caps: u32,
        reserved: [u32; 3],
    }
    unsafe extern "C" {
        fn ioctl(fd: i32, request: usize, out: usize) -> i32;
    }
    let Ok(file) = OpenOptions::new()
        .read(true)
        .custom_flags(0x800 | 0x20000)
        .open(path)
    else {
        return false;
    };
    let mut caps: Caps = unsafe { std::mem::zeroed() };
    if unsafe {
        ioctl(
            file.as_raw_fd(),
            0x80685600,
            (&mut caps as *mut Caps) as usize,
        )
    } != 0
    {
        return false;
    }
    let bits = if caps.caps & 0x80000000 != 0 {
        caps.device_caps
    } else {
        caps.caps
    };
    capture_only_capabilities(bits)
}
fn acl(path: &Path, uid: u32) -> Result<Option<String>, String> {
    let out = Command::new("/usr/bin/timeout")
        .args(["--signal=KILL", "2", "/usr/bin/getfacl", "-cpn", "--"])
        .arg(path)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("Cannot read native camera permissions".into());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    if text
        .lines()
        .find_map(|s| s.strip_prefix("mask::"))
        .is_some_and(|s| !s.starts_with("rw"))
    {
        return Err("Native camera has a restricted ACL mask".into());
    }
    let key = format!("user:{uid}:");
    Ok(text
        .lines()
        .find_map(|s| s.strip_prefix(&key))
        .map(|s| s.split_whitespace().next().unwrap_or("").into()))
}
fn set_acl(path: &Path, uid: u32, permission: Option<&str>) -> Result<(), String> {
    let mut cmd = Command::new("/usr/bin/timeout");
    cmd.args(["--signal=KILL", "2", "/usr/bin/setfacl", "--no-mask"]);
    if let Some(p) = permission {
        if !["---", "r--", "-w-", "rw-", "--x", "r-x", "-wx", "rwx"].contains(&p) {
            return Err("Invalid saved camera permission".into());
        }
        cmd.args(["--modify", &format!("u:{uid}:{p}")]);
    } else {
        cmd.args(["--remove", &format!("u:{uid}")]);
    }
    let s = cmd
        .arg("--")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;
    if s.success() {
        Ok(())
    } else {
        Err("Cannot update native camera permissions".into())
    }
}
fn journal(user: &str) -> PathBuf {
    PathBuf::from(format!("/run/fnrdp-host-auth-{user}/native-cameras.json"))
}
struct Grant {
    user: String,
    uid: u32,
    entries: Vec<J>,
}
impl Grant {
    fn save(&self) -> Result<(), String> {
        crate::storage::atomic_write(
            &journal(&self.user),
            J::Array(self.entries.clone()).encode().as_bytes(),
            false,
        )
    }
    fn refresh(&mut self) -> Result<(), String> {
        // Unplugged/replaced device nodes cannot retain an ACL. Forget their
        // obsolete identities so a long session's hotplug journal stays bounded.
        let before = self.entries.len();
        self.entries.retain(|item| {
            let name = item["name"].str();
            name_valid(name)
                && device_valid(
                    &Path::new("/dev").join(name),
                    Some((item["device"].int() as u64, item["inode"].int() as u64)),
                )
        });
        if self.entries.len() != before {
            self.save()?;
        }
        for item in fs::read_dir("/dev")
            .map_err(|e| e.to_string())?
            .flatten()
            .take(4096)
        {
            let name = item.file_name().to_string_lossy().into_owned();
            let path = item.path();
            if !name_valid(&name) || !device_valid(&path, None) {
                continue;
            }
            let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
            if let Some(old) = self.entries.iter().find(|v| {
                v["name"].str() == name
                    && v["device"].int() as u64 == metadata.rdev()
                    && v["inode"].int() as u64 == metadata.ino()
            }) {
                if acl(&path, self.uid)?.as_deref() != Some("rw-")
                    && !super::super::session::owns_physical_console(self.uid)
                {
                    let _ = old;
                    set_acl(&path, self.uid, Some("rw-"))?;
                }
                continue;
            }
            if !capture_device(&path) {
                continue;
            }
            let previous = acl(&path, self.uid)?;
            if previous.as_deref().is_some_and(|p| p.starts_with("rw")) {
                continue;
            }
            self.entries.push(J::obj([
                ("name", name.into()),
                ("device", (metadata.rdev() as i64).into()),
                ("inode", (metadata.ino() as i64).into()),
                ("previous", previous.map(J::from).unwrap_or(J::Null)),
            ]));
            self.save()?;
            set_acl(&path, self.uid, Some("rw-"))?;
        }
        Ok(())
    }
}
impl Drop for Grant {
    fn drop(&mut self) {
        if let Err(error) = cleanup_uid(&self.user, self.uid) {
            eprintln!("Native camera cleanup: {error}");
        }
    }
}
fn cleanup_uid(user: &str, uid: u32) -> Result<(), String> {
    let path = journal(user);
    let bytes = match fs::read(&path) {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    if !fs::symlink_metadata(&path)
        .is_ok_and(|m| m.uid() == 0 && m.is_file() && m.mode() & 0o077 == 0 && m.len() <= 131072)
    {
        return Err("Invalid native camera recovery journal".into());
    }
    let entries = J::parse(&bytes)?;
    let local = super::super::session::owns_physical_console(uid);
    for item in entries.arr().iter().take(256) {
        let name = item["name"].str();
        if !name_valid(name) {
            continue;
        }
        let device = Path::new("/dev").join(name);
        if !local
            && device_valid(
                &device,
                Some((item["device"].int() as u64, item["inode"].int() as u64)),
            )
            && acl(&device, uid)?.as_deref() == Some("rw-")
        {
            set_acl(
                &device,
                uid,
                if item["previous"] == J::Null {
                    None
                } else {
                    Some(item["previous"].str())
                },
            )?;
        }
    }
    fs::remove_file(path).map_err(|e| e.to_string())
}
pub(crate) fn cleanup(user: &str) -> Result<(), String> {
    if super::super::auth::uid() != 0 || !super::super::auth::valid_user(user) {
        return Err("Native camera cleanup requires the account guard".into());
    }
    let out = Command::new("/usr/bin/id")
        .args(["-u", user])
        .output()
        .map_err(|e| e.to_string())?;
    let uid = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<u32>()
        .map_err(|_| "Invalid camera account")?;
    if !out.status.success() || uid < 1000 {
        return Err("Invalid camera account".into());
    }
    cleanup_uid(user, uid)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_and_codec_devices_do_not_receive_camera_permissions() {
        for bits in [1, 0x1000, 0x05230001] {
            assert!(capture_only_capabilities(bits));
        }
        for bits in [0, 2, 0x2000, 0x4000, 0x8000, 1 | 2, 0x1000 | 0x2000] {
            assert!(!capture_only_capabilities(bits));
        }
    }
    #[test]
    fn only_capture_device_paths_can_enter_the_journal() {
        for n in ["video0", "video31"] {
            assert!(name_valid(n));
        }
        for n in [
            "../video0",
            "video",
            "radio0",
            "video0/../input",
            "video-1",
            "video1x",
            "video1234567",
        ] {
            assert!(!name_valid(n));
        }
        assert!(!device_valid(Path::new("/dev/null"), None));
    }
}
