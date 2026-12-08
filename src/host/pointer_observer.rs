//! Read only the compositor observer associated with our captured socket.
use crate::pointer_mode::Mode;
use std::{
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{FileTypeExt, MetadataExt},
            net::UnixStream,
        },
    },
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};
pub struct Reader {
    path: PathBuf,
    adapter: PathBuf,
    stream: Option<UnixStream>,
    buffer: Vec<u8>,
    retry: Instant,
    mode: Mode,
}
const SCRIPT: &str = "fnrdp-pointer-observer";
fn scripting(method: &str, args: &[&str]) -> Option<crate::json::J> {
    let output = Command::new("/usr/bin/busctl")
        .args([
            "--user",
            "--auto-start=no",
            "--timeout=2",
            "--json=short",
            "call",
            "org.kde.KWin",
            "/Scripting",
            "org.kde.kwin.Scripting",
            method,
        ])
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| crate::json::J::parse(&output.stdout).ok())?
        .and_then(|j| j["data"].arr().first().cloned())
}
fn load_script(adapter: &std::path::Path) -> bool {
    // This is called only after connecting to the observer socket failed.
    // A failed QML import still counts as loaded in KWin. Retire that stale
    // registration instead of preventing recovery for the rest of the login.
    if scripting("isScriptLoaded", &["s", SCRIPT]).is_some_and(|v| v.bool())
        && !scripting("unloadScript", &["s", SCRIPT]).is_some_and(|v| v.bool())
    {
        eprintln!("FNRDP pointer observer recovery: could not unload inactive script");
        return false;
    }
    let Ok(entrypoint) = std::fs::read_to_string(adapter) else {
        return false;
    };
    let entrypoint = entrypoint.trim();
    if entrypoint.len() != 26
        || !entrypoint.starts_with('b')
        || !entrypoint.ends_with("/main.qml")
        || !entrypoint.as_bytes()[1..17]
            .iter()
            .all(u8::is_ascii_hexdigit)
    {
        return false;
    }
    let Some(directory) = adapter.parent() else {
        return false;
    };
    let path = directory.join(entrypoint);
    let Some(_) = scripting(
        "loadDeclarativeScript",
        &["ss", &path.to_string_lossy(), SCRIPT],
    )
    .map(|v| v.int())
    .filter(|v| *v >= 0) else {
        return false;
    };
    // KWin currently allocates IDs from its script count. Removing a script
    // from the middle can leave its replacement sharing another script's ID.
    // Use the supported manager start method; running scripts are left alone.
    let ok = Command::new("/usr/bin/busctl")
        .args([
            "--user",
            "--auto-start=no",
            "--timeout=2",
            "call",
            "org.kde.KWin",
            "/Scripting",
            "org.kde.kwin.Scripting",
            "start",
        ])
        .output()
        .is_ok_and(|out| out.status.success());
    if !ok {
        let _ = scripting("unloadScript", &["s", SCRIPT]);
    }
    ok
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
        length: *mut u32,
    ) -> i32;
}
impl Reader {
    pub fn new(socket: &str) -> Self {
        Self::with_adapter(
            socket,
            std::path::Path::new("/usr/share/fnrdp/pointer/entrypoint"),
        )
    }
    // Alternate package roots are useful for isolated compositor regressions;
    // normal host callers always use the installed package entrypoint above.
    pub(crate) fn with_adapter(socket: &str, adapter: &std::path::Path) -> Self {
        let mut path = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default())
            .join(socket)
            .into_os_string();
        path.push(".fnrdp-pointer");
        let path = PathBuf::from(path);
        let mut stream = connect(&path);
        if stream.is_none() {
            load_script(adapter);
            stream = connect(&path);
        }
        Self {
            path,
            adapter: adapter.into(),
            stream,
            buffer: Vec::new(),
            // KWin starts declarative scripts asynchronously. Do not unload a
            // newly requested script on the first immediate host-loop poll.
            retry: Instant::now() + Duration::from_secs(1),
            mode: Mode::default(),
        }
    }
    fn connect(&self) -> Option<UnixStream> {
        connect(&self.path)
    }
    pub fn poll(&mut self) -> Mode {
        if self.stream.is_none() && Instant::now() >= self.retry {
            self.stream = self.connect();
            if self.stream.is_none() {
                load_script(&self.adapter);
                self.stream = self.connect();
            }
            self.retry = Instant::now() + Duration::from_secs(1);
        }
        self.read_available_status()
    }
}
fn connect(path: &std::path::Path) -> Option<UnixStream> {
    let parent = std::fs::metadata(path.parent()?).ok()?;
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_socket() || meta.uid() != parent.uid() {
        return None;
    }
    let stream = UnixStream::connect(path).ok()?;
    stream.set_nonblocking(true).ok()?;
    let mut peer = Credentials {
        pid: 0,
        uid: u32::MAX,
        gid: 0,
    };
    let mut size = std::mem::size_of::<Credentials>() as u32;
    if unsafe {
        getsockopt(
            stream.as_raw_fd(),
            1,
            17,
            (&mut peer as *mut Credentials).cast(),
            &mut size,
        )
    } != 0
        || peer.uid != parent.uid()
    {
        return None;
    }
    Some(stream)
}
impl Reader {
    fn read_available_status(&mut self) -> Mode {
        let mut failed = false;
        if let Some(stream) = &mut self.stream {
            let mut bytes = [0u8; 256];
            for _ in 0..4 {
                match stream.read(&mut bytes) {
                    Ok(0) => {
                        failed = true;
                        break;
                    }
                    Ok(count) => {
                        self.buffer.extend_from_slice(&bytes[..count]);
                        while self.buffer.len() >= 16 {
                            let Some(mode) = decode(&self.buffer[..16]) else {
                                failed = true;
                                break;
                            };
                            self.mode = mode;
                            self.buffer.drain(..16);
                        }
                        if failed {
                            break;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => {
                        failed = true;
                        break;
                    }
                }
            }
        }
        if failed {
            self.stream = None;
            self.buffer.clear();
            self.mode.available = false;
            self.mode.locked = false;
        }
        self.mode
    }
}
/// A separate status reader keeps synchronous position replies out of the
/// asynchronous capture-state stream. Only active absolute input queries it.
pub struct Position {
    reader: Reader,
    stream: Option<UnixStream>,
    retry: Instant,
}
impl Position {
    pub fn new(socket: &str) -> Self {
        Self {
            reader: Reader::new(socket),
            stream: None,
            retry: Instant::now(),
        }
    }
    pub fn get(&mut self) -> Option<(bool, i32, i32)> {
        if self.stream.is_none() {
            if Instant::now() < self.retry {
                return None;
            }
            self.retry = Instant::now() + Duration::from_secs(1);
            let stream = self.reader.connect()?;
            stream.set_nonblocking(false).ok()?;
            stream
                .set_read_timeout(Some(Duration::from_millis(10)))
                .ok()?;
            stream
                .set_write_timeout(Some(Duration::from_millis(10)))
                .ok()?;
            self.stream = Some(stream);
        }
        let result = query_position(self.stream.as_mut()?);
        if result.is_none() {
            self.stream = None;
        }
        result
    }
}
fn query_position(stream: &mut UnixStream) -> Option<(bool, i32, i32)> {
    let mut query = [0u8; 16];
    query[..5].copy_from_slice(b"FNPQ\x01");
    stream.write_all(&query).ok()?;
    // Ignore bounded asynchronous lock changes that preceded this reply.
    for _ in 0..8 {
        let mut bytes = [0u8; 16];
        stream.read_exact(&mut bytes).ok()?;
        if decode(&bytes).is_some() {
            continue;
        }
        if &bytes[..4] != b"FNPP" || bytes[4] != 1 || bytes[5] > 1 || bytes[6..8] != [0, 0] {
            return None;
        }
        return Some((
            bytes[5] != 0,
            i32::from_le_bytes(bytes[8..12].try_into().ok()?),
            i32::from_le_bytes(bytes[12..].try_into().ok()?),
        ));
    }
    None
}
fn decode(bytes: &[u8]) -> Option<Mode> {
    if bytes.len() != 16
        || &bytes[..4] != b"FNPL"
        || bytes[4] != 1
        || bytes[5] > 1
        || bytes[6..8] != [0, 0]
    {
        return None;
    }
    Some(Mode {
        available: true,
        locked: bytes[5] != 0,
        generation: u64::from_le_bytes(bytes[8..].try_into().ok()?),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn position_queries_ignore_lock_notifications_and_preserve_fractional_coordinates() {
        let (mut server, mut client) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let worker = std::thread::spawn(move || {
            let mut query = [0; 16];
            server.read_exact(&mut query).unwrap();
            assert_eq!(&query[..5], b"FNPQ\x01");
            assert_eq!(query[5..], [0; 11]);
            let mut status = [0; 16];
            status[..5].copy_from_slice(b"FNPL\x01");
            server.write_all(&status).unwrap();
            let mut position = [0; 16];
            position[..6].copy_from_slice(b"FNPP\x01\x01");
            position[8..12].copy_from_slice(&(-25601i32).to_le_bytes());
            position[12..].copy_from_slice(&(12345i32).to_le_bytes());
            server.write_all(&position[..7]).unwrap();
            server.write_all(&position[7..]).unwrap();
        });
        assert_eq!(query_position(&mut client), Some((true, -25601, 12345)));
        worker.join().unwrap();
    }
    #[test]
    fn fragmented_status_and_disconnect_preserve_the_last_generation() {
        let (mut writer, stream) = UnixStream::pair().unwrap();
        stream.set_nonblocking(true).unwrap();
        let mut reader = Reader {
            path: PathBuf::new(),
            adapter: PathBuf::new(),
            stream: Some(stream),
            buffer: Vec::new(),
            retry: Instant::now() + Duration::from_secs(60),
            mode: Mode::default(),
        };
        let mut bytes = [0u8; 16];
        bytes[..4].copy_from_slice(b"FNPL");
        bytes[4] = 1;
        bytes[5] = 1;
        bytes[8..].copy_from_slice(&7u64.to_le_bytes());
        writer.write_all(&bytes[..7]).unwrap();
        assert_eq!(reader.poll(), Mode::default());
        writer.write_all(&bytes[7..]).unwrap();
        let locked = Mode {
            available: true,
            locked: true,
            generation: 7,
        };
        assert_eq!(reader.poll(), locked);
        drop(writer);
        assert_eq!(
            reader.poll(),
            Mode {
                available: false,
                locked: false,
                ..locked
            }
        );
        assert!(reader.stream.is_none());
        assert!(reader.buffer.is_empty());
    }
    #[test]
    fn only_the_bounded_versioned_observer_status_is_accepted() {
        let mut bytes = [0u8; 16];
        bytes[..4].copy_from_slice(b"FNPL");
        bytes[4] = 1;
        bytes[5] = 1;
        assert_eq!(
            decode(&bytes),
            Some(Mode {
                available: true,
                locked: true,
                generation: 0
            })
        );
        bytes[5] = 2;
        assert!(decode(&bytes).is_none());
        bytes[5] = 1;
        bytes[4] = 9;
        assert!(decode(&bytes).is_none());
        assert!(decode(&bytes[..15]).is_none());
    }
}
