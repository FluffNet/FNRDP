//! Standard RDPDR drives and printers over FreeRDP's secured static channel.
use crate::{json::J, rdp::abi::*};
use std::{
    collections::BTreeMap,
    ffi::{CString, c_char, c_void},
    fs,
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    },
    path::PathBuf,
    process::Command,
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
mod cache;
mod location;
pub(super) mod mount;
pub(super) mod printing;
mod wire;
const BLOCK: usize = 1024 * 1024;
const PACKET: usize = 16 * 1024 * 1024;
unsafe extern "C" {
    fn getsockopt(fd: i32, level: i32, option: i32, data: *mut c_void, len: *mut u32) -> i32;
}
pub(super) fn peer_uid(socket: &UnixStream) -> Option<u32> {
    let mut c = [0u32; 3];
    let mut n = 12;
    (unsafe { getsockopt(socket.as_raw_fd(), 1, 17, c.as_mut_ptr().cast(), &mut n) } == 0
        && n == 12)
        .then_some(c[1])
}
pub(super) fn same_user(socket: &UnixStream) -> bool {
    peer_uid(socket) == Some(super::auth::uid())
}
pub(super) fn send(socket: &mut UnixStream, value: &J) -> Result<(), String> {
    let bytes = value.encode();
    if bytes.len() > PACKET {
        return Err("Device message too large".into());
    }
    socket
        .write_all(&(bytes.len() as u32).to_le_bytes())
        .and_then(|()| socket.write_all(bytes.as_bytes()))
        .map_err(|e| e.to_string())
}
pub(super) fn receive(socket: &mut UnixStream) -> Result<J, String> {
    let mut h = [0; 4];
    socket.read_exact(&mut h).map_err(|e| e.to_string())?;
    let n = u32::from_le_bytes(h) as usize;
    if n == 0 || n > PACKET {
        return Err("Invalid device message size".into());
    }
    let mut b = vec![0; n];
    socket.read_exact(&mut b).map_err(|e| e.to_string())?;
    J::parse(&b)
}
pub(super) fn hex(bytes: &[u8]) -> String {
    const D: &[u8] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(D[(b >> 4) as usize] as char);
        out.push(D[(b & 15) as usize] as char)
    }
    out
}
pub(super) fn unhex(text: &str) -> Option<Vec<u8>> {
    if text.len() > BLOCK * 2 || text.len() % 2 != 0 {
        return None;
    }
    text.as_bytes()
        .chunks_exact(2)
        .map(|s| Some((s[0] as char).to_digit(16)? as u8 * 16 + (s[1] as char).to_digit(16)? as u8))
        .collect()
}
fn error(status: u32) -> i32 {
    match status {
        0 => 0,
        0x80000006 | 0xc0000011 => 61,
        0xc000000f | 0xc0000034 | 0xc000003a => 2,
        0xc0000022 | 0xc0000043 => 13,
        0xc0000054 | 0xc0000055 => 11,
        0xc0000035 => 17,
        0xc0000101 => 39,
        0xc00000ba => 21,
        0xc0000103 => 20,
        0xc000000d => 22,
        0xc000007f => 28,
        0xc00000bb => 95,
        _ => 5,
    }
}
fn entry(name: &str, size: i64, directory: bool, time: i64) -> J {
    J::obj([
        ("name", name.into()),
        ("size", size.max(0).into()),
        ("directory", directory.into()),
        ("mtime", time.into()),
    ])
}
struct State {
    native: Mutex<BTreeMap<u32, bool>>,
    reads: Mutex<cache::Cache>,
    drives: Mutex<BTreeMap<String, u32>>,
    printers: Mutex<Vec<printing::Printer>>,
    stop: Arc<AtomicBool>,
}
fn native(c: &wire::Client, s: &State, device: u32) -> bool {
    if let Some(value) = s.native.lock().unwrap().get(&device) {
        return *value;
    }
    let value = c
        .posix(device, &J::obj([("op", "capabilities".into())]))
        .is_ok_and(|v| v["fnrdp-posix"].int() == 1);
    s.native.lock().unwrap().insert(device, value);
    value
}
fn valid_component(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name
            .chars()
            .any(|c| c == '/' || c == '\\' || c == ':' || c.is_control())
}
fn path(s: &State, value: &str) -> Result<(u32, CString), i32> {
    if !value.starts_with('/') || value.len() > 32000 {
        return Err(36);
    }
    let parts = value[1..].split('/').collect::<Vec<_>>();
    if parts.iter().any(|p| !valid_component(p)) {
        return Err(22);
    }
    let id = *s.drives.lock().unwrap().get(parts[0]).ok_or(2)?;
    Ok((
        id,
        CString::new(format!("/{}", parts[1..].join("/"))).map_err(|_| 22)?,
    ))
}
fn with_file<T>(
    c: &wire::Client,
    d: u32,
    path: &str,
    access: u32,
    options: u32,
    f: impl FnOnce(u32) -> Result<T, i32>,
) -> Result<T, i32> {
    let file = c.open(d, path, access, 1, options)?;
    let result = f(file);
    let closed = c.close(d, file);
    result.and_then(|v| closed.map(|()| v))
}
fn execute(c: &wire::Client, s: &State, r: &J) -> Result<J, i32> {
    let op = r["op"].str();
    if op == "ping" {
        return Ok((!s.drives.lock().map_err(|_| 5)?.is_empty()).into());
    }
    if op == "list" && r["path"].str() == "/" {
        return Ok(J::Array(
            s.drives
                .lock()
                .unwrap()
                .keys()
                .map(|n| entry(n, 0, true, 0))
                .collect(),
        ));
    }
    let root_drive;
    let input_path = if op == "statfs" && r["path"].str() == "/" {
        root_drive = format!("/{}", s.drives.lock().unwrap().keys().next().ok_or(19)?);
        root_drive.as_str()
    } else {
        r["path"].str()
    };
    let (device, p) = path(s, input_path)?;
    let p = p.to_str().map_err(|_| 84)?;
    if matches!(
        op,
        "stat"
            | "times"
            | "chmod"
            | "chown"
            | "readlink"
            | "symlink"
            | "link"
            | "getxattr"
            | "setxattr"
            | "listxattr"
            | "removexattr"
            | "lock"
            | "unlock-owner"
    ) {
        if native(c, s, device) {
            let mut request = r.clone();
            if let J::Object(ref mut fields) = request {
                fields.insert("path".into(), p.into());
                if op == "link" {
                    let (old_device, old) = path(s, r["oldpath"].str())?;
                    if old_device != device {
                        return Err(18);
                    }
                    fields.insert("oldpath".into(), old.to_str().map_err(|_| 84)?.into());
                }
            }
            return c.posix(device, &request);
        }
        if !matches!(op, "stat" | "chmod" | "times" | "lock") {
            return Err(95);
        }
        if op == "lock" {
            // MS-RDPEFS can set/unset Windows byte-range locks. It has no
            // GETLK equivalent, so do not pretend a conflict query succeeded.
            if r["query"].bool() || r["whence"].int() != 0 {
                return Err(95);
            }
            let start = r["start"].str().parse::<u64>().map_err(|_| 22)?;
            let length = r["length"].str().parse::<u64>().map_err(|_| 22)?;
            let length = if length == 0 {
                (i64::MAX as u64).checked_sub(start).ok_or(22)?
            } else {
                length
            };
            let operation = match r["type"].int() {
                0 => 2,
                1 => 3,
                2 => 4,
                _ => return Err(22),
            };
            let mut body = Vec::new();
            wire::w32(&mut body, operation);
            wire::w32(&mut body, 0);
            wire::w32(&mut body, 1);
            body.resize(32, 0);
            wire::w64(&mut body, length);
            wire::w64(&mut body, start);
            let file = u32::try_from(r["file"].int()).map_err(|_| 9)?;
            return c.call(device, file, 17, 0, body).map(|_| J::Null);
        }
    }
    let offset = r["offset"].int();
    if offset < 0 {
        return Err(22);
    }
    let file = u32::try_from(r["file"].int()).map_err(|_| 9)?;
    if matches!(op, "write" | "truncate" | "rename" | "unlink" | "rmdir")
        || op == "open" && r["write"].bool()
    {
        s.reads.lock().unwrap().clear();
    }
    match op {
        "list" => c.list(device, p),
        "stat" => with_file(c, device, p, 0x00100080, 0, |f| {
            let basic = c.info(device, f, 4)?;
            let standard = c.info(device, f, 5)?;
            let mut v = entry(
                "",
                wire::u64at(&standard, 8)? as i64,
                *standard.get(21).ok_or(5)? != 0,
                wire::unix_time(wire::u64at(&basic, 16)?),
            );
            if let J::Object(ref mut fields) = v {
                fields.insert(
                    "readonly".into(),
                    (wire::u32at(&basic, 32)? & 1 != 0).into(),
                );
                fields.insert(
                    "atime".into(),
                    wire::unix_time(wire::u64at(&basic, 8)?).into(),
                );
            }
            Ok(v)
        }),
        "open" => {
            let f = c.open(
                device,
                p,
                if r["write"].bool() {
                    0x0012019f
                } else {
                    0x00120089
                },
                r["disposition"].int() as u32,
                0x40,
            )?;
            Ok(J::obj([
                ("device", (device as i64).into()),
                ("file", (f as i64).into()),
            ]))
        }
        "read" => {
            let length = r["length"].int().clamp(0, BLOCK as i64) as usize;
            if length >= 65536 {
                if let Some(bytes) =
                    s.reads
                        .lock()
                        .unwrap()
                        .get(device, file, offset as u64, length)
                {
                    return Ok(hex(&bytes).into());
                }
                let bytes = c.read(device, file, offset as u64, BLOCK as u32)?;
                let reply = hex(&bytes[..length.min(bytes.len())]);
                s.reads
                    .lock()
                    .unwrap()
                    .insert(device, file, offset as u64, bytes);
                Ok(reply.into())
            } else {
                Ok(hex(&c.read(device, file, offset as u64, length as u32)?).into())
            }
        }
        "write" => Ok((c.write(
            device,
            file,
            offset as u64,
            &unhex(r["data"].str()).ok_or(22)?,
        )? as i64)
            .into()),
        "close" => {
            s.reads.lock().unwrap().remove(device, file);
            c.close(device, file).map(|()| J::Null)
        }
        "truncate" => {
            let size = r["size"].int();
            if size < 0 {
                return Err(22);
            }
            with_file(c, device, p, 0x0012019f, 0, |f| {
                c.set(device, f, 20, &(size as u64).to_le_bytes())
            })
            .map(|()| J::Null)
        }
        "times" | "chmod" => with_file(c, device, p, 0x00100180, 0, |f| {
            let current = c.info(device, f, 4)?;
            let mut b = current.get(..36).ok_or(5)?.to_vec();
            let mut attrs = wire::u32at(&current, 32)?;
            if op == "times" {
                // FreeRDP treats a newer ChangeTime as LastWriteTime. Leave
                // it unspecified when explicitly setting an older mtime.
                b[24..32].fill(0);
                for (at, key) in [(8, "atime"), (16, "mtime")] {
                    let t = r[key].int();
                    if t >= 0 {
                        let v = (t as u64)
                            .checked_add(11644473600)
                            .and_then(|n| n.checked_mul(10000000))
                            .ok_or(75)?;
                        b[at..at + 8].copy_from_slice(&v.to_le_bytes())
                    }
                }
            } else {
                if r["mode"].int() & 0o222 == 0 {
                    attrs |= 1
                } else {
                    attrs &= !1
                }
            }
            b[32..36].copy_from_slice(&(if attrs == 0 { 0x80 } else { attrs }).to_le_bytes());
            c.set(device, f, 4, &b)?;
            // mstsc may accept a combined update without applying its times.
            // Verify the result and retry only the requested timestamps, with
            // unrelated fields left unspecified, when that actually occurs.
            let applied = c.info(device, f, 4)?;
            let matches = |value: &[u8]| -> Result<bool, i32> {
                let times = op != "times"
                    || [(8, "atime"), (16, "mtime")].into_iter().all(|(at, key)| {
                        r[key].int() < 0 || value.get(at..at + 8) == b.get(at..at + 8)
                    });
                Ok(times && wire::u32at(value, 32)? & 1 == attrs & 1)
            };
            if !matches(&applied)? {
                if op == "times" {
                    let mut times_only = b.clone();
                    times_only[..8].fill(0);
                    times_only[32..36].fill(0);
                    c.set(device, f, 4, &times_only)?;
                    if matches(&c.info(device, f, 4)?)? {
                        return Ok(());
                    }
                }
                return Err(95);
            }
            // WinPR updates DOS attributes before restoring owner-write mode.
            // On a readonly POSIX inode its first xattr update can be denied,
            // leaving a stale DOS readonly bit even though chmod succeeded.
            // Reapply the same idempotent writable attributes after that mode
            // transition, so a following rename/delete sees consistent flags.
            if op == "chmod" && r["mode"].int() & 0o222 != 0 {
                c.set(device, f, 4, &b)?;
            }
            Ok(())
        })
        .map(|()| J::Null),
        "mkdir" => {
            let f = c.open(device, p, 0x0012019f, 2, 1)?;
            c.close(device, f).map(|()| J::Null)
        }
        "unlink" | "rmdir" => with_file(
            c,
            device,
            p,
            0x00110000,
            if op == "rmdir" { 1 } else { 0x40 },
            |f| c.set(device, f, 13, &[1]),
        )
        .map(|()| J::Null),
        "rename" => {
            let (d, new) = path(s, r["newpath"].str())?;
            if d != device {
                return Err(18);
            }
            let name = wire::text(&new.to_string_lossy().replace('/', "\\"));
            let mut b = vec![u8::from(r["replace"].bool()), 0];
            wire::w32(&mut b, (name.len() - 2) as u32);
            b.extend(&name[..name.len() - 2]);
            with_file(c, device, p, 0x00110000, 0, |f| c.set(device, f, 10, &b)).map(|()| J::Null)
        }
        "statfs" => with_file(c, device, p, 0x00100080, 0, |f| {
            let mut b = vec![];
            wire::w32(&mut b, 3);
            b.resize(32, 0);
            let data = c.call(device, f, 10, 0, b)?;
            let data = data.get(4..).ok_or(5)?;
            let unit = wire::u32at(data, 16)? as u64 * wire::u32at(data, 20)? as u64;
            Ok(J::obj([
                (
                    "total",
                    (wire::u64at(data, 0)?
                        .saturating_mul(unit)
                        .min(i64::MAX as u64) as i64)
                        .into(),
                ),
                (
                    "free",
                    (wire::u64at(data, 8)?
                        .saturating_mul(unit)
                        .min(i64::MAX as u64) as i64)
                        .into(),
                ),
            ]))
        }),
        "flush" => c.call(device, file, 9, 0, vec![0; 32]).map(|_| J::Null),
        _ => Err(95),
    }
}
pub struct Channel {
    shared: Arc<State>,
    worker: Option<thread::JoinHandle<()>>,
    transport: Option<thread::JoinHandle<()>>,
    printing: Option<printing::Manager>,
    socket: PathBuf,
    unit: String,
}
impl Channel {
    pub unsafe fn new(vcm: *mut c_void, _context: *mut Context) -> Result<Self, String> {
        let root = PathBuf::from(
            std::env::var("FNRDP_HOST_RUNTIME").map_err(|_| "Missing device runtime")?,
        );
        let socket = root.join("devices.sock");
        let _ = fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).map_err(|e| e.to_string())?;
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let shared = Arc::new(State {
            native: Mutex::new(BTreeMap::new()),
            reads: Mutex::new(cache::Cache::new()),
            drives: Mutex::new(BTreeMap::new()),
            printers: Mutex::new(Vec::new()),
            stop: Arc::new(AtomicBool::new(false)),
        });
        let (client, transport) = wire::start(vcm, shared.clone())?;
        let printing = printing::Manager::start(client.clone(), shared.clone(), root.clone())?;
        let state = shared.clone();
        let worker = thread::spawn(move || {
            let started = Instant::now();
            while !state.stop.load(Ordering::Acquire) && started.elapsed() < Duration::from_secs(15)
            {
                match listener.accept() {
                    Ok((mut socket, _)) if same_user(&socket) => {
                        let _ = socket.set_read_timeout(Some(Duration::from_secs(3)));
                        let _ = socket.set_write_timeout(Some(Duration::from_secs(3)));
                        while !state.stop.load(Ordering::Acquire) {
                            let Ok(r) = receive(&mut socket) else { break };
                            let reply = match execute(&client, &state, &r) {
                                Ok(v) => J::obj([("error", 0.into()), ("value", v)]),
                                Err(e) => J::obj([("error", e.into()), ("value", J::Null)]),
                            };
                            if send(&mut socket, &reply).is_err() {
                                break;
                            }
                        }
                        break;
                    }
                    _ => thread::sleep(Duration::from_millis(25)),
                }
            }
        });
        let result = Self {
            shared,
            worker: Some(worker),
            transport: Some(transport),
            printing: Some(printing),
            socket,
            unit: format!("fnrdp-drives-{}.service", std::process::id()),
        };
        let output = Command::new("/usr/bin/systemd-run")
            .args([
                "--user",
                "--quiet",
                "--collect",
                &format!("--unit={}", result.unit),
                &format!("--setenv=FNRDP_HOST_RUNTIME={}", root.display()),
                &format!("--property=RuntimeDirectory=fnrdp-drives-{}", std::process::id()),
                "--property=RuntimeDirectoryMode=0700",
                "--property=ExecStopPost=/usr/bin/fnrdp-host --unmount-drives",
                "/usr/bin/fnrdp-host",
                "--mount-drives",
                result.socket.to_str().ok_or("Invalid runtime")?,
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            result.shared.stop.store(true, Ordering::Release);
            return Err(String::from_utf8_lossy(&output.stderr).into());
        }
        eprintln!("Client folder and printer channels ready");
        Ok(result)
    }
}
impl Drop for Channel {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.printing.take();
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
        if let Some(w) = self.transport.take() {
            let _ = w.join();
        }
        let _ = Command::new("/usr/bin/systemctl")
            .args(["--user", "stop", &self.unit])
            .output();
        let _ = fs::remove_file(&self.socket);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn client_paths_and_payloads_are_bounded() {
        let s = State {
            native: Mutex::new(BTreeMap::new()),
            reads: Mutex::new(cache::Cache::new()),
            drives: Mutex::new(BTreeMap::from([("Shared".into(), 4)])),
            printers: Mutex::new(vec![]),
            stop: Arc::new(AtomicBool::new(false)),
        };
        assert!(path(&s, "/Shared/hello.txt").is_ok());
        for p in [
            "/Shared/../secret",
            "/Shared/a\\b",
            "/Shared/C:file",
            "/Shared//file",
            "Shared/file",
        ] {
            assert!(path(&s, p).is_err())
        }
        assert_eq!(unhex(&hex(&[0, 127, 255])), Some(vec![0, 127, 255]));
        assert!(unhex("zz").is_none());
        assert!(unhex(&"00".repeat(BLOCK + 1)).is_none());
    }
}
