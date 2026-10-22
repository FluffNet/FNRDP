//! Native Rust CUPS backend. Jobs cross a private same-account Unix socket;
//! no unauthenticated localhost print server or Windows companion is used.
use super::*;
use std::{
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    sync::atomic::AtomicUsize,
};
#[derive(Clone)]
pub struct Printer {
    pub id: u32,
    pub name: String,
    driver: String,
    flags: u32,
}
impl Printer {
    pub fn announce(id: u32, b: &[u8]) -> Result<Self, i32> {
        let flags = wire::u32at(b, 0)?;
        let pnp = wire::u32at(b, 8)? as usize;
        let driver = wire::u32at(b, 12)? as usize;
        let name = wire::u32at(b, 16)? as usize;
        if pnp > 4096 || driver > 4096 || name > 4096 {
            return Err(5);
        }
        let driver = wire::string(b.get(24 + pnp..24 + pnp + driver).ok_or(5)?)?;
        let at = 24 + pnp + wire::u32at(b, 12)? as usize;
        let name = wire::string(b.get(at..at + name).ok_or(5)?)?;
        if name.is_empty() || name.chars().any(char::is_control) {
            return Err(22);
        }
        Ok(Self {
            id,
            name,
            driver,
            flags,
        })
    }
}
fn queue(uid: u32, pid: u32, device: u32) -> String {
    format!("FNRDP-{uid}-{pid}-{device}")
}
fn broker_path(user: &str) -> String {
    format!("/run/fnrdp-host-auth-{user}/printers.sock")
}
fn register(p: &Printer) -> Result<UnixStream, String> {
    let user = std::env::var("USER").map_err(|e| e.to_string())?;
    let mut s = UnixStream::connect(broker_path(&user)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(15)))
        .map_err(|e| e.to_string())?;
    send(
        &mut s,
        &J::obj([
            ("id", (p.id as i64).into()),
            ("pid", (std::process::id() as i64).into()),
            ("name", p.name.as_str().into()),
        ]),
    )?;
    let r = receive(&mut s)?;
    if !r["ok"].bool() {
        return Err(r["error"].str().into());
    }
    s.set_read_timeout(None).map_err(|e| e.to_string())?;
    Ok(s)
}
unsafe extern "C" {
    fn geteuid() -> u32;
    fn setgroups(size: usize, groups: *const u32) -> i32;
    fn setgid(gid: u32) -> i32;
    fn setuid(uid: u32) -> i32;
    fn chown(path: *const c_char, uid: u32, gid: u32) -> i32;
}
fn identity(user: &str, group: bool) -> Result<u32, String> {
    let o = Command::new("/usr/bin/id")
        .args([if group { "-g" } else { "-u" }, user])
        .output()
        .map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err("Unknown account".into());
    }
    String::from_utf8_lossy(&o.stdout)
        .trim()
        .parse()
        .map_err(|_| "Invalid account".into())
}
/// Runs only in the existing root account broker. Each socket is a lease for
/// one queue, restricted to that account and removed on disconnect or failure.
pub fn cleanup(user: &str) -> Result<(), String> {
    if unsafe { geteuid() } != 0 || !super::super::auth::valid_user(user) {
        return Err("Printer cleanup requires its account service".into());
    }
    let uid = identity(user, false)?;
    if uid < 1000 {
        return Err("Invalid printer account".into());
    }
    let out = Command::new("/usr/bin/lpstat")
        .args(["-v"])
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| e.to_string())?;
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Some(name) = line
            .strip_prefix("device for ")
            .and_then(|s| s.split_once(':').map(|(n, _)| n))
        else {
            continue;
        };
        let prefix = format!("FNRDP-{uid}-");
        let Some(tail) = name.strip_prefix(&prefix) else {
            continue;
        };
        if tail.split('-').count() == 2 && tail.split('-').all(|v| v.parse::<u32>().is_ok()) {
            let _ = Command::new("/usr/bin/lpadmin").args(["-x", name]).output();
        }
    }
    Ok(())
}
pub fn broker(user: &str, uid: u32) -> Result<(), String> {
    if unsafe { geteuid() } != 0 || !super::super::auth::valid_user(user) || uid < 1000 {
        return Err("Invalid printer broker account".into());
    }
    cleanup(user)?;
    let p = broker_path(user);
    let _ = fs::remove_file(&p);
    let listener = UnixListener::bind(&p).map_err(|e| e.to_string())?;
    fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    let name = CString::new(p).unwrap();
    if unsafe { chown(name.as_ptr(), uid, identity(user, true)?) } != 0 {
        return Err("Cannot protect printer broker".into());
    }
    let count = Arc::new(AtomicUsize::new(0));
    for s in listener.incoming() {
        let Ok(mut socket) = s else { continue };
        if peer_uid(&socket) != Some(uid) || count.load(Ordering::Acquire) >= 32 {
            continue;
        }
        count.fetch_add(1, Ordering::AcqRel);
        let count = count.clone();
        let user = user.to_owned();
        thread::spawn(move || {
            let _ = socket.set_read_timeout(Some(Duration::from_secs(5)));
            let _ = socket.set_write_timeout(Some(Duration::from_secs(5)));
            let mut owned = None;
            let result = (|| -> Result<(), String> {
                let r = receive(&mut socket)?;
                let device = u32::try_from(r["id"].int()).map_err(|_| "Invalid printer ID")?;
                let pid = u32::try_from(r["pid"].int()).map_err(|_| "Invalid host PID")?;
                let meta = fs::metadata(format!("/proc/{pid}")).map_err(|e| e.to_string())?;
                if meta.uid() != uid {
                    return Err("Printer host belongs to another account".into());
                }
                let label = r["name"].str();
                if label.is_empty() || label.len() > 512 || label.chars().any(char::is_control) {
                    return Err("Invalid printer name".into());
                }
                let name = queue(uid, pid, device);
                let uri = format!("fnrdp://{user}/{pid}/{device}");
                let out = Command::new("/usr/bin/lpadmin")
                    .args([
                        "-p",
                        &name,
                        "-E",
                        "-v",
                        &uri,
                        "-D",
                        &format!("{label} (Remote Desktop)"),
                        "-P",
                        "/usr/share/fnrdp/remote-printer.ppd",
                        "-u",
                        &format!("allow:{user},root"),
                        "-o",
                        "printer-is-shared=false",
                        "-o",
                        "job-error-policy=abort-job",
                    ])
                    .output()
                    .map_err(|e| e.to_string())?;
                if !out.status.success() {
                    return Err(String::from_utf8_lossy(&out.stderr).into());
                }
                owned = Some(name);
                Ok(())
            })();
            let reply = match &result {
                Ok(()) => J::obj([("ok", true.into())]),
                Err(e) => J::obj([("ok", false.into()), ("error", e.as_str().into())]),
            };
            let _ = send(&mut socket, &reply);
            if result.is_ok() {
                let _ = socket.set_read_timeout(None);
                let _ = socket.read(&mut [0]);
            }
            if let Some(name) = owned {
                let _ = Command::new("/usr/bin/lpadmin")
                    .args(["-x", &name])
                    .output();
            }
            count.fetch_sub(1, Ordering::AcqRel);
        });
    }
    Ok(())
}
struct Lease {
    _socket: UnixStream,
}
pub struct Manager {
    worker: Option<thread::JoinHandle<()>>,
    socket: PathBuf,
}
impl Manager {
    pub(super) fn start(
        client: wire::Client,
        state: Arc<State>,
        root: PathBuf,
    ) -> Result<Self, String> {
        let socket = root.join("printing.sock");
        let _ = fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).map_err(|e| e.to_string())?;
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let worker = thread::spawn(move || {
            let mut leases: BTreeMap<u32, Lease> = BTreeMap::new();
            let mut attempted = std::collections::BTreeSet::new();
            while !state.stop.load(Ordering::Acquire) {
                let printers = state.printers.lock().unwrap().clone();
                leases.retain(|id, _| printers.iter().any(|p| p.id == *id));
                for p in &printers {
                    if attempted.insert(p.id) {
                        match register(p) {
                            Ok(socket) => {
                                eprintln!("Redirected printer ready: {} ({})", p.name, p.driver);
                                leases.insert(p.id, Lease { _socket: socket });
                            }
                            Err(e) => eprintln!("Printer registration: {e}"),
                        }
                    }
                }
                if let Ok((mut socket, _)) = listener.accept() {
                    if same_user(&socket) {
                        let _ = socket.set_read_timeout(Some(Duration::from_secs(30)));
                        let _ = socket.set_write_timeout(Some(Duration::from_secs(10)));
                        let result = job(&client, &printers, &root, &mut socket);
                        let r = match result {
                            Ok(()) => J::obj([("ok", true.into())]),
                            Err(e) => {
                                eprintln!("Remote print job: {e}");
                                J::obj([("ok", false.into()), ("error", e.into())])
                            }
                        };
                        let _ = send(&mut socket, &r);
                    }
                }
                thread::sleep(Duration::from_millis(100));
            }
        });
        Ok(Self {
            worker: Some(worker),
            socket,
        })
    }
}
impl Drop for Manager {
    fn drop(&mut self) {
        if let Some(t) = self.worker.take() {
            let _ = t.join();
        }
        let _ = fs::remove_file(&self.socket);
    }
}
fn job(
    client: &wire::Client,
    printers: &[Printer],
    root: &std::path::Path,
    socket: &mut UnixStream,
) -> Result<(), String> {
    let r = receive(socket)?;
    let id = u32::try_from(r["id"].int()).map_err(|_| "Invalid printer")?;
    let p = printers
        .iter()
        .find(|p| p.id == id)
        .ok_or("Printer is no longer connected")?;
    let length = u64::try_from(r["length"].int()).map_err(|_| "Invalid print length")?;
    if length > 512 * 1024 * 1024 {
        return Err("Print job exceeds 512 MiB".into());
    }
    let folder = root.join(format!("print-job-{}", std::process::id()));
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(folder.clone());
    let input = folder.join("input.pdf");
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&input)
        .map_err(|e| e.to_string())?;
    let copied = std::io::copy(&mut socket.take(length), &mut f).map_err(|e| e.to_string())?;
    if copied != length {
        return Err("Truncated print job".into());
    }
    drop(f);
    let xps = p.flags & 0x10 != 0;
    let driver = p.driver.to_ascii_lowercase();
    let device = if xps {
        "xpswrite"
    } else if driver.contains("pcl") || driver.contains("laserjet") {
        "pxlcolor"
    } else {
        "ps2write"
    };
    // CUPS/FreeRDP Linux clients conventionally accept PostScript. A PDF
    // printer explicitly advertised as PDF can receive the original document.
    let direct = !xps && driver.contains("pdf");
    let output = folder.join("rendered.prn");
    let path = if direct {
        input.clone()
    } else {
        let mut child = Command::new("/usr/bin/gs")
            .args([
                "-q",
                "-dSAFER",
                "-dBATCH",
                "-dNOPAUSE",
                &format!("-sDEVICE={device}"),
                &format!("-sOutputFile={}", output.display()),
            ])
            .arg(&input)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let start = Instant::now();
        loop {
            if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
                if !s.success() {
                    return Err("Printer rendering failed".into());
                }
                break;
            }
            if start.elapsed() > Duration::from_secs(60) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Printer rendering timed out".into());
            }
            thread::sleep(Duration::from_millis(25));
        }
        output
    };
    if xps {
        client
            .xps(id)
            .map_err(|e| format!("XPS printer negotiation: {e}"))?;
    }
    let copies = r["copies"].int().clamp(1, 100);
    for _ in 0..copies {
        let file = client
            .open(id, "", 0x40000000, 1, 0)
            .map_err(|e| format!("Opening client printer: {e}"))?;
        let result = (|| {
            let mut input = fs::File::open(&path).map_err(|e| e.to_string())?;
            let mut b = vec![0; BLOCK];
            loop {
                let n = input.read(&mut b).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                let mut at = 0;
                while at < n {
                    let written = client
                        .write(id, file, 0, &b[at..n])
                        .map_err(|e| format!("Writing client printer: {e}"))?
                        as usize;
                    if written == 0 {
                        return Err("Printer accepted no data".into());
                    }
                    at += written;
                }
            }
            Ok(())
        })();
        let closed = client
            .close(id, file)
            .map_err(|e| format!("Closing client print job: {e}"));
        result.and(closed)?;
    }
    Ok(())
}
/// CUPS invokes this installed backend as root, as required by its backend
/// permissions. Open only the supplied spool input, then permanently drop to
/// the enrolled account before connecting to the account's protected socket.
pub fn backend(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        println!("network fnrdp \"Remote Desktop\" \"Remote Desktop printer\"");
        return Ok(());
    }
    if args.len() < 5 {
        return Err("Invalid CUPS backend arguments".into());
    }
    let uri = std::env::var("DEVICE_URI").map_err(|_| "Missing printer URI")?;
    let parts = uri
        .strip_prefix("fnrdp://")
        .ok_or("Invalid printer URI")?
        .split('/')
        .collect::<Vec<_>>();
    if parts.len() != 3 || !super::super::auth::valid_user(parts[0]) {
        return Err("Invalid printer URI".into());
    }
    let user = parts[0];
    let uid = identity(user, false)?;
    if uid < 1000 {
        return Err("Invalid printer account".into());
    }
    let pid = parts[1].parse::<u32>().map_err(|_| "Invalid host PID")?;
    let id = parts[2].parse::<u32>().map_err(|_| "Invalid printer ID")?;
    let source: Box<dyn Read> = if let Some(path) = args.get(5) {
        Box::new(
            fs::OpenOptions::new()
                .read(true)
                .custom_flags(0x20000)
                .open(path)
                .map_err(|e| e.to_string())?,
        )
    } else {
        Box::new(std::io::stdin())
    };
    if unsafe { geteuid() } == 0 {
        let gid = identity(user, true)?;
        if unsafe { setgroups(0, ptr::null()) } != 0
            || unsafe { setgid(gid) } != 0
            || unsafe { setuid(uid) } != 0
        {
            return Err("Cannot drop print backend privileges".into());
        }
    } else if super::super::auth::uid() != uid {
        return Err("Printer belongs to another account".into());
    }
    let root = PathBuf::from(format!("/run/fnrdp-host-{user}"));
    let temp = root.join(format!("cups-{}-{}.pdf", std::process::id(), id));
    let mut spool = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)
        .map_err(|e| e.to_string())?;
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let _cleanup = Cleanup(temp);
    let n = std::io::copy(&mut source.take(512 * 1024 * 1024 + 1), &mut spool)
        .map_err(|e| e.to_string())?;
    if n > 512 * 1024 * 1024 {
        return Err("Print job too large".into());
    }
    use std::io::{Seek, SeekFrom};
    spool.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut socket = UnixStream::connect(root.join("printing.sock")).map_err(|e| e.to_string())?;
    if !same_user(&socket) {
        return Err("Printer socket belongs to another account".into());
    }
    let meta = fs::metadata(format!("/proc/{pid}")).map_err(|e| e.to_string())?;
    if meta.uid() != uid {
        return Err("Print session ended".into());
    }
    socket
        .set_write_timeout(Some(Duration::from_secs(30)))
        .map_err(|e| e.to_string())?;
    socket
        .set_read_timeout(Some(Duration::from_secs(120)))
        .map_err(|e| e.to_string())?;
    send(
        &mut socket,
        &J::obj([
            ("id", (id as i64).into()),
            ("length", (n as i64).into()),
            (
                "copies",
                args[3]
                    .parse::<i64>()
                    .map_err(|_| "Invalid copy count")?
                    .clamp(1, 100)
                    .into(),
            ),
        ]),
    )?;
    std::io::copy(&mut spool, &mut socket).map_err(|e| e.to_string())?;
    let result = receive(&mut socket)?;
    if result["ok"].bool() {
        Ok(())
    } else {
        Err(result["error"].str().into())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn printer_announcements_are_bounded_and_unicode() {
        let mut b = vec![0; 24];
        let d = wire::text("PostScript");
        let n = wire::text("Test שלום");
        b[12..16].copy_from_slice(&(d.len() as u32).to_le_bytes());
        b[16..20].copy_from_slice(&(n.len() as u32).to_le_bytes());
        b.extend(d);
        b.extend(n);
        assert_eq!(Printer::announce(7, &b).unwrap().name, "Test שלום");
        b[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Printer::announce(7, &b).is_err());
    }
}
