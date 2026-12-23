//! Narrow UDisks authorization, leased by the root authentication broker.
//! No user-writable flags, group membership, logind activation or cached grants.
use super::{auth, guard};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{FileTypeExt, MetadataExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    process::Command,
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

#[derive(Default)]
pub(super) struct Access {
    next: u64,
    leases: BTreeMap<u64, Vec<Desktop>>,
}
#[derive(Clone)]
struct Desktop {
    leader: u32,
    started: u64,
    scope: String,
}
pub(super) struct Lease {
    state: Arc<Mutex<Access>>,
    id: u64,
    uid: u32,
}

fn output(args: &[&str]) -> Result<String, String> {
    let out = Command::new("/usr/bin/timeout")
        .args(["2s", "/usr/bin/loginctl"])
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("Cannot verify the storage desktop session".into());
    }
    String::from_utf8(out.stdout).map_err(|e| e.to_string())
}
fn property<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        line.split_once('=')
            .filter(|(key, _)| *key == name)
            .map(|(_, value)| value)
    })
}
fn start_time(stat: &str) -> Option<u64> {
    // comm can contain whitespace and parentheses. Field 22 follows its LAST ')'.
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()
}
fn process(pid: u32, uid: u32) -> Option<(u64, String)> {
    if pid == 0 {
        return None;
    }
    let before = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let started = start_time(&before)?;
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let ids: Vec<_> = status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))?
        .split_whitespace()
        .map(str::parse::<u32>)
        .collect::<Result<_, _>>()
        .ok()?;
    if ids.len() != 4 || ids.iter().any(|id| *id != uid) {
        return None;
    }
    let groups = fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    let scope = groups
        .lines()
        .find_map(|line| line.strip_prefix("0::"))?
        .to_owned();
    let after = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    (start_time(&after)? == started).then_some((started, scope))
}
fn descendant(path: &str, parent: &str) -> bool {
    path == parent
        || path
            .strip_prefix(parent)
            .is_some_and(|tail| tail.starts_with('/'))
}
fn desktop_scope(scope: &str, uid: u32, session: &str) -> bool {
    scope == format!("/user.slice/user-{uid}.slice/session-{session}.scope")
}
fn caller_scope(scope: &str, uid: u32, desktop: &Desktop) -> bool {
    descendant(scope, &desktop.scope)
        || descendant(
            scope,
            &format!("/user.slice/user-{uid}.slice/user@{uid}.service"),
        )
}
impl Lease {
    pub(super) fn acquire(state: Arc<Mutex<Access>>, uid: u32) -> Result<Self, String> {
        if auth::uid() != 0 {
            return Err("Storage leases require the root account broker".into());
        }
        let mut desktops = Vec::new();
        for id in guard::checked_sessions(uid)? {
            let properties = output(&[
                "show-session",
                &id,
                "-p",
                "User",
                "-p",
                "Class",
                "-p",
                "Type",
                "-p",
                "Leader",
            ])?;
            if property(&properties, "User").and_then(|s| s.parse::<u32>().ok()) != Some(uid)
                || property(&properties, "Class") != Some("user")
                || !matches!(property(&properties, "Type"), Some("wayland" | "x11"))
            {
                continue;
            }
            let leader = property(&properties, "Leader")
                .and_then(|s| s.parse::<u32>().ok())
                .ok_or("Missing desktop leader")?;
            let (started, scope) = process(leader, uid).ok_or("Desktop identity is unavailable")?;
            if !desktop_scope(&scope, uid, &id) {
                return Err("Unexpected desktop control group".into());
            }
            desktops.push(Desktop {
                leader,
                started,
                scope,
            });
        }
        if desktops.is_empty() {
            return Err("No verified graphical desktop for storage access".into());
        }
        let mut access = state.lock().unwrap();
        access.next = access
            .next
            .checked_add(1)
            .ok_or("Storage lease counter exhausted")?;
        let id = access.next;
        access.leases.insert(id, desktops);
        drop(access);
        eprintln!("Storage permission event=granted uid={uid} lease={id}");
        Ok(Self { state, id, uid })
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.state.lock().unwrap().leases.remove(&self.id);
        eprintln!(
            "Storage permission event=revoked uid={} lease={}",
            self.uid, self.id
        );
    }
}
impl Access {
    fn allowed(&self, pid: u32, uid: u32) -> bool {
        if self.leases.is_empty() {
            return false;
        }
        let Some((_, scope)) = process(pid, uid) else {
            return false;
        };
        self.leases.values().flatten().any(|desktop| {
            caller_scope(&scope, uid, desktop)
                && process(desktop.leader, uid).is_some_and(|(started, scope)| {
                    started == desktop.started && scope == desktop.scope
                })
        })
    }
}
#[repr(C)]
struct Credentials {
    pid: i32,
    uid: u32,
    gid: u32,
}
unsafe extern "C" {
    fn getsockopt(
        fd: i32,
        level: i32,
        option: i32,
        value: *mut std::ffi::c_void,
        len: *mut u32,
    ) -> i32;
}
fn peer(stream: &UnixStream) -> Option<u32> {
    let mut credentials = Credentials {
        pid: 0,
        uid: u32::MAX,
        gid: u32::MAX,
    };
    let mut size = std::mem::size_of::<Credentials>() as u32;
    (unsafe {
        getsockopt(
            stream.as_raw_fd(),
            1,
            17,
            (&mut credentials as *mut Credentials).cast(),
            &mut size,
        )
    } == 0
        && size as usize == std::mem::size_of::<Credentials>())
    .then_some(credentials.uid)
}
fn trusted_peer(uid: Option<u32>, polkit: u32) -> bool {
    uid == Some(0) || uid == Some(polkit)
}

// Called once at root broker startup, before any login can acquire a lease.
pub(super) fn start(user: &str, uid: u32, state: Arc<Mutex<Access>>) -> Result<(), String> {
    let account = Command::new("/usr/bin/id")
        .args(["-u", "polkitd"])
        .output()
        .map_err(|e| e.to_string())?;
    let polkit: u32 = String::from_utf8_lossy(&account.stdout)
        .trim()
        .parse()
        .map_err(|_| "Missing polkitd account")?;
    if !account.status.success() || polkit == 0 {
        return Err("Invalid polkitd account".into());
    }
    let path = format!("/run/fnrdp-host-auth-{user}/storage.sock");
    match fs::remove_file(&path) {
        Ok(()) => (),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(error) => return Err(error.to_string()),
    }
    let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;
    // Only root or polkitd may QUERY. All mutations are internal authenticated
    // RAII leases. The public socket never accepts grants or disk operations.
    fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).map_err(|e| e.to_string())?;
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            if !trusted_peer(peer(&stream), polkit) {
                continue;
            }
            let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
            let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
            let mut pid = [0; 4];
            if stream.read_exact(&mut pid).is_err() {
                continue;
            }
            let allowed = state.lock().unwrap().allowed(u32::from_le_bytes(pid), uid);
            let _ = stream.write_all(&[u8::from(allowed)]);
        }
    });
    Ok(())
}
// Unprivileged polkit helper. Positive replies must come from the root broker.
pub(super) fn check(args: &[String]) -> Result<(), String> {
    if args.len() != 2 || !auth::valid_user(&args[0]) {
        return Err("Invalid storage permission query".into());
    }
    let pid: u32 = args[1].parse().map_err(|_| "Invalid storage subject PID")?;
    let path = format!("/run/fnrdp-host-auth-{}/storage.sock", args[0]);
    let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    if metadata.uid() != 0 || !metadata.file_type().is_socket() {
        return Err("Untrusted storage broker".into());
    }
    let mut stream = UnixStream::connect(path).map_err(|e| e.to_string())?;
    if peer(&stream) != Some(0) {
        return Err("Untrusted storage broker peer".into());
    }
    stream
        .set_read_timeout(Some(Duration::from_millis(750)))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_millis(750)))
        .map_err(|e| e.to_string())?;
    stream
        .write_all(&pid.to_le_bytes())
        .map_err(|e| e.to_string())?;
    let mut reply = [0];
    stream.read_exact(&mut reply).map_err(|e| e.to_string())?;
    if reply != [1] {
        return Err("No authenticated storage lease for this process".into());
    }
    println!("yes");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scope_boundaries_exclude_ssh_other_users_and_prefix_lookalikes() {
        let desktop = Desktop {
            leader: 12,
            started: 34,
            scope: "/user.slice/user-1001.slice/session-4.scope".into(),
        };
        for good in [
            desktop.scope.as_str(),
            "/user.slice/user-1001.slice/session-4.scope/app",
            "/user.slice/user-1001.slice/user@1001.service/app.slice/app-dolphin.scope",
        ] {
            assert!(caller_scope(good, 1001, &desktop));
        }
        for bad in [
            "/user.slice/user-1001.slice/session-5.scope",
            "/user.slice/user-1002.slice/user@1002.service/app",
            "/user.slice/user-1001.slice/user@1001.service-fake/app",
            "/system.slice/sshd.service",
            "/user.slice/user-1001.slice/session-4.scope-fake",
        ] {
            assert!(!caller_scope(bad, 1001, &desktop));
        }
    }
    #[test]
    fn overlapping_connections_revoke_only_their_own_lease() {
        let state = Arc::new(Mutex::new(Access::default()));
        state.lock().unwrap().leases.insert(1, vec![]);
        state.lock().unwrap().leases.insert(2, vec![]);
        drop(Lease {
            state: state.clone(),
            id: 1,
            uid: 1001,
        });
        assert_eq!(
            state
                .lock()
                .unwrap()
                .leases
                .keys()
                .copied()
                .collect::<Vec<_>>(),
            [2]
        );
        drop(Lease {
            state: state.clone(),
            id: 2,
            uid: 1001,
        });
        assert!(state.lock().unwrap().leases.is_empty());
    }
    #[test]
    fn empty_lease_and_untrusted_peers_fail_closed() {
        assert!(!Access::default().allowed(std::process::id(), 1001));
        assert!(!trusted_peer(Some(1001), 102));
        assert!(!trusted_peer(None, 102));
        assert!(trusted_peer(Some(102), 102));
        assert!(trusted_peer(Some(0), 102));
    }
    #[test]
    fn comm_parentheses_do_not_shift_process_identity() {
        let stat = format!(
            "99 (name ) with spaces) S {} 12345 0",
            vec!["0"; 18].join(" ")
        );
        assert_eq!(start_time(&stat), Some(12345));
        assert_eq!(start_time("invalid"), None);
    }
}
