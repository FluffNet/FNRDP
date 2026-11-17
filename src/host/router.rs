//! Shared public port, independent unprivileged account workers. The standard
//! mstshash hint is routing data only. TLS/NLA and PAM remain end to end in the
//! selected account worker, which rejects a different delegated username.
use super::auth;
use std::{
    fs,
    io::{Read, Write},
    net::{Shutdown, SocketAddr, TcpStream},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::Duration,
};
static CLIENTS: AtomicUsize = AtomicUsize::new(0);
struct ClientCount;
impl Drop for ClientCount {
    fn drop(&mut self) {
        CLIENTS.fetch_sub(1, Ordering::AcqRel);
    }
}
#[derive(Clone)]
struct Route {
    user: String,
    uid: u32,
    port: u16,
}
fn routes() -> Vec<Route> {
    let Ok(entries) = fs::read_dir("/run") else {
        return Vec::new();
    };
    let mut routes = Vec::new();
    for item in entries.flatten() {
        let name = item.file_name();
        let Some(user) = name
            .to_str()
            .and_then(|n| n.strip_prefix("fnrdp-host-"))
            .filter(|u| auth::valid_user(u))
        else {
            continue;
        };
        let Ok(dir) = fs::symlink_metadata(item.path()) else {
            continue;
        };
        if !dir.is_dir() || dir.uid() < 1000 {
            continue;
        }
        let Ok(uid) = Command::new("/usr/bin/id").args(["-u", user]).output() else {
            continue;
        };
        if !uid.status.success()
            || String::from_utf8_lossy(&uid.stdout)
                .trim()
                .parse::<u32>()
                .ok()
                != Some(dir.uid())
        {
            continue;
        }
        let Ok(mut file) = fs::OpenOptions::new()
            .read(true)
            .custom_flags(0x20000)
            .open(item.path().join("listener"))
        else {
            continue;
        };
        if !file
            .metadata()
            .is_ok_and(|m| m.is_file() && m.uid() == dir.uid() && m.len() < 16)
        {
            continue;
        }
        let mut text = String::new();
        if file.read_to_string(&mut text).is_err() {
            continue;
        }
        let Ok(port) = text.trim().parse::<u16>() else {
            continue;
        };
        if port < 1024 {
            continue;
        }
        let Ok(active) = Command::new("/usr/bin/systemctl")
            .args(["is-active", &format!("fnrdp-host@{user}.service")])
            .output()
        else {
            continue;
        };
        if active.status.success() {
            routes.push(Route {
                user: user.into(),
                uid: dir.uid(),
                port,
            });
        }
    }
    routes.sort_by_key(|r| r.uid);
    routes
}
#[derive(Debug, PartialEq)]
struct Hint {
    user: String,
    redirected: bool,
}
fn hint(packet: &[u8]) -> Option<Hint> {
    let payload = packet.get(11..)?;
    let (cookie, redirected) = if let Some(cookie) = payload.strip_prefix(b"Cookie: mstshash=") {
        (cookie, false)
    } else {
        (payload.strip_prefix(b"Cookie: msts=FNRDP:")?, true)
    };
    let end = cookie.windows(2).position(|b| b == b"\r\n")?;
    if end == 0 || end > 128 {
        return None;
    }
    let value = std::str::from_utf8(&cookie[..end]).ok()?;
    let value = value.rsplit('\\').next()?.split('@').next()?;
    auth::valid_user(value).then(|| Hint { user: value.to_owned(), redirected })
}
fn select<'a>(routes: &'a [Route], hint: Option<&Hint>) -> Option<&'a Route> {
    if let Some(hint) = hint {
        let user = &hint.user;
        if let Some(exact) = routes.iter().find(|r| r.user.eq_ignore_ascii_case(user)) {
            return Some(exact);
        }
        // Older mstsc releases truncate the ANSI cookie at nine characters.
        if !hint.redirected && user.len() == 9 {
            let mut matches = routes.iter().filter(|r| {
                r.user
                    .get(..9)
                    .is_some_and(|p| p.eq_ignore_ascii_case(user))
            });
            if let Some(first) = matches.next() {
                if matches.next().is_none() {
                    return Some(first);
                }
            }
        }
        if hint.redirected {
            // Explicit host redirection must reach that exact account, or
            // fail. Falling back here could create a redirection loop.
            return None;
        }
    }
    // mstsc can retain another server's mstshash after its visible username
    // changes. Like an absent hint, this is only preliminary routing data.
    // TLS Client Info selects the actual account before any desktop/device
    // access; a different eligible account is explicitly redirected there.
    // NLA still checks delegated credentials in the selected worker.
    routes.first()
}
// A hintless TLS retry may reach any worker before Client Info reveals the
// account. Redirect through the same public listener before opening a desktop
// or graphics channel. This is routing only; the target still authenticates.
pub unsafe fn redirect(peer: *mut crate::rdp::abi::HostPeer, user: &str) -> bool {
    use std::ffi::{CString, c_char, c_void};
    unsafe extern "C" {
        fn redirection_new() -> *mut c_void;
        fn redirection_free(value: *mut c_void);
        fn redirection_set_flags(value: *mut c_void, flags: u32) -> i32;
        fn redirection_set_byte_option(
            value: *mut c_void,
            flag: u32,
            data: *const u8,
            length: usize,
        ) -> i32;
        fn redirection_set_string_option(value: *mut c_void, flag: u32, text: *const c_char)
        -> i32;
    }
    if !auth::valid_user(user) {
        return false;
    }
    let user_name = CString::new(user).unwrap();
    // Clients add the Cookie: msts= wrapper and CRLF themselves. Including a
    // second wrapper/terminator corrupts the following negotiation request.
    let token = format!("FNRDP:{user}");
    unsafe {
        let value = redirection_new();
        if value.is_null() {
            return false;
        }
        let sent = redirection_set_flags(value, 2 | 4) != 0
            && redirection_set_byte_option(value, 2, token.as_ptr(), token.len()) != 0
            && redirection_set_string_option(value, 4, user_name.as_ptr()) != 0
            && (*peer)
                .SendServerRedirection
                .is_some_and(|send| send(peer, value) != 0);
        redirection_free(value);
        sent
    }
}
fn forward(mut client: TcpStream) -> Result<(), String> {
    let _count = ClientCount;
    super::connection::configure(&client)?;
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    let mut header = [0; 4];
    client.read_exact(&mut header).map_err(|e| e.to_string())?;
    let length = u16::from_be_bytes([header[2], header[3]]) as usize;
    if header[..2] != [3, 0] || !(19..=8192).contains(&length) {
        return Err("Invalid initial RDP packet".into());
    }
    let mut packet = vec![0; length];
    packet[..4].copy_from_slice(&header);
    client
        .read_exact(&mut packet[4..])
        .map_err(|e| e.to_string())?;
    if packet.get(5) != Some(&0xe0) {
        return Err("Not an RDP connection request".into());
    }
    let username = hint(&packet);
    let started = std::time::Instant::now();
    let route = loop {
        if let Some(route) = select(&routes(), username.as_ref()).cloned() {
            break route;
        }
        if started.elapsed() >= Duration::from_secs(10) {
            return Err("No available desktop account matches this routing hint".into());
        }
        thread::sleep(Duration::from_millis(100));
    };
    let address: SocketAddr = ([127, 0, 0, 1], route.port).into();
    let mut backend =
        TcpStream::connect_timeout(&address, Duration::from_secs(2)).map_err(|e| e.to_string())?;
    client.set_read_timeout(None).map_err(|e| e.to_string())?;
    client.set_nodelay(true).map_err(|e| e.to_string())?;
    backend.set_nodelay(true).map_err(|e| e.to_string())?;
    backend.write_all(&packet).map_err(|e| e.to_string())?;
    let mut incoming = client.try_clone().map_err(|e| e.to_string())?;
    let mut outgoing = backend.try_clone().map_err(|e| e.to_string())?;
    eprintln!("Routing RDP connection to account {}", route.user);
    let reader = thread::spawn(move || {
        let _ = std::io::copy(&mut outgoing, &mut incoming);
        let _ = incoming.shutdown(Shutdown::Both);
        let _ = outgoing.shutdown(Shutdown::Both);
    });
    let _ = std::io::copy(&mut client, &mut backend);
    let _ = client.shutdown(Shutdown::Both);
    let _ = backend.shutdown(Shutdown::Both);
    let _ = reader.join();
    Ok(())
}
pub fn run() -> Result<(), String> {
    let port = super::listener_settings::DEFAULT_PORT;
    let listener = super::listener_settings::bind(port)
        .map_err(|e| format!("Cannot open the shared RDP port: {e}"))?;
    // Account workers opt in independently. Keep the shared encrypted-datagram
    // listener available even when the router itself has no worker options.
    if std::env::var("FNRDP_UDP").as_deref() != Ok("0") {
        thread::spawn(move || {
            if let Err(error) = crate::transport::broker::run(port) {
                eprintln!("UDP listener unavailable; using TCP: {error}");
            }
        });
    }
    eprintln!(
        "Shared FNRDP listener ready on port {port}; authentication follows each account's policy"
    );
    super::listener_settings::notify_ready()?;
    for client in listener.incoming() {
        let client = client.map_err(|e| e.to_string())?;
        if CLIENTS.fetch_add(1, Ordering::AcqRel) >= 32 {
            CLIENTS.fetch_sub(1, Ordering::AcqRel);
            continue;
        }
        thread::spawn(move || {
            if let Err(e) = forward(client) {
                eprintln!("RDP routing: {e}");
            }
        });
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_windows_hint_does_not_block_the_actual_login() {
        let mut packet = vec![0; 11];
        packet.extend(b"Cookie: mstshash=DOMAIN\\sy\r\n");
        let advisory = |user: &str| Hint { user: user.into(), redirected: false };
        let explicit = |user: &str| Hint { user: user.into(), redirected: true };
        assert_eq!(hint(&packet), Some(advisory("sy")));
        let mut redirected = vec![0; 11];
        redirected.extend(b"Cookie: msts=FNRDP:sy\r\n");
        assert_eq!(hint(&redirected), Some(explicit("sy")));
        let routes = [
            Route {
                user: "sy".into(),
                uid: 1001,
                port: 40001,
            },
            Route {
                user: "fnrdpqa".into(),
                uid: 1002,
                port: 40002,
            },
        ];
        assert_eq!(select(&routes, Some(&advisory("fnrdpqa"))).unwrap().uid, 1002);
        assert_eq!(select(&routes, Some(&advisory("notready"))).unwrap().uid, 1001);
        assert!(select(&routes, Some(&explicit("notready"))).is_none());
        // The reported failure: mstsc shows shy, but sends cached sy from a
        // different server. The only worker must still offer normal sign-in.
        let shy = [Route { user: "shy".into(), uid: 1000, port: 40003 }];
        assert_eq!(select(&shy, hint(&packet).as_ref()).unwrap().uid, 1000);
        assert!(select(&shy, hint(&redirected).as_ref()).is_none());
        assert!(select(&[], Some(&advisory("sy"))).is_none());
        assert_eq!(select(&routes, None).unwrap().uid, 1001);
        let routes = [
            Route {
                user: "longusernameone".into(),
                uid: 1001,
                port: 40001,
            },
            Route {
                user: "longusernametwo".into(),
                uid: 1002,
                port: 40002,
            },
        ];
        assert_eq!(select(&routes, Some(&advisory("longusern"))).unwrap().uid, 1001);
        assert!(select(&routes, Some(&explicit("longusern"))).is_none());
        assert_eq!(select(&routes[..1], Some(&advisory("longusern"))).unwrap().uid, 1001);
        for bad in [
            b"Cookie: mstshash=../sy\r\n".as_slice(),
            b"Cookie: mstshash=\0sy\r\n",
            b"Cookie: mstshash=sy",
        ] {
            let mut packet = vec![0; 11];
            packet.extend(bad);
            assert!(hint(&packet).is_none());
        }
    }
}
