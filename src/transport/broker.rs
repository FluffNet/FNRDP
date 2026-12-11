//! UDP routing carries encrypted datagrams only. The unprivileged account
//! worker verifies TLS and its issued cookie; this broker grants no session.
use std::{
    collections::HashMap,
    fs,
    io::Read,
    net::{SocketAddr, UdpSocket},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::{Duration, Instant},
};
struct Route {
    socket: UdpSocket,
    last: Instant,
}
fn backend(hash: Option<[u8; 32]>, account: Option<&Path>) -> Option<u16> {
    let name = hash.map(|hash| {
        format!(
            "udp-{}",
            hash.iter().map(|b| format!("{b:02x}")).collect::<String>()
        )
    });
    let mut candidate = None;
    let directories = match account {
        Some(path) => vec![path.to_path_buf()],
        None => fs::read_dir("/run").ok()?.flatten().take(4096)
            .filter(|entry| entry.file_name().to_str().is_some_and(|name| name.starts_with("fnrdp-host-")))
            .map(|entry| entry.path()).collect(),
    };
    for directory in directories {
        let Ok(dir) = fs::symlink_metadata(&directory) else {
            continue;
        };
        if !dir.is_dir() || dir.uid() < 1000 || dir.mode() & 0o022 != 0 {
            continue;
        }
        let files = if let Some(name) = &name {
            vec![directory.join(name)]
        } else {
            fs::read_dir(&directory)
                .ok()?
                .flatten()
                .take(64)
                .filter(|f| {
                    f.file_name()
                        .to_str()
                        .is_some_and(|n| n.starts_with("udp-"))
                })
                .map(|f| f.path())
                .collect()
        };
        for path in files {
            let Ok(mut file) = fs::OpenOptions::new()
                .read(true)
                .custom_flags(0x20000)
                .open(path)
            else {
                continue;
            };
            if !file.metadata().is_ok_and(|m| {
                m.is_file()
                    && m.uid() == dir.uid()
                    && m.mode() & 0o022 == 0
                    && m.len() < 16
                    && m.modified().is_ok_and(|t| {
                        t.elapsed().is_ok_and(|age| {
                            // Keep a pending offer routable during bounded retries.
                            // Legacy SYNs still require exactly one matching offer;
                            // the worker verifies TLS and the full secret cookie.
                            age < Duration::from_secs(60)
                        })
                    })
            }) {
                continue;
            }
            let mut text = String::new();
            if file.read_to_string(&mut text).is_err() {
                continue;
            }
            if let Ok(port) = text.trim().parse::<u16>()
                && port >= 1024
            {
                if name.is_some() {
                    return Some(port);
                }
                // Older mstsc SYNs carry no hash. Only an unambiguous pending
                // authenticated TCP offer may bootstrap their TLS tunnel.
                // Concurrent ambiguous offers stay on TCP. The worker still
                // verifies the exact secret cookie before accepting any data.
                if candidate.is_some() {
                    return None;
                }
                candidate = Some(port);
            }
        }
    }
    candidate
}
pub fn run(port: u16) -> std::io::Result<()> {
    serve(UdpSocket::bind(("0.0.0.0", port))?, None)
}

pub fn bind(port: u16) -> std::io::Result<UdpSocket> {
    UdpSocket::bind(("::", port)).or_else(|error| match error.raw_os_error() {
        Some(97 | 99) => UdpSocket::bind(("0.0.0.0", port)),
        _ => Err(error),
    })
}

pub fn serve(socket: UdpSocket, account: Option<&Path>) -> std::io::Result<()> {
    let port = socket.local_addr()?.port();
    super::socket::configure(&socket);
    socket.set_nonblocking(true)?;
    eprintln!("FNRDP encrypted UDP routing ready on port {port}");
    let mut routes: HashMap<SocketAddr, Route> = HashMap::new();
    let mut packet = [0u8; 2048];
    let mut budget = 64usize;
    let mut refill = Instant::now();
    loop {
        if refill.elapsed() >= Duration::from_secs(1) {
            budget = 64;
            refill = Instant::now();
        }
        for _ in 0..256 {
            let (length, address) = match socket.recv_from(&mut packet) {
                Ok(value) => value,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            };
            if length > 1232 {
                continue;
            }
            if !routes.contains_key(&address) {
                if routes.len() >= 32 || budget == 0 {
                    continue;
                }
                budget -= 1;
                if !super::reliable::initial_syn(&packet[..length]) {
                    continue;
                }
                let hash = super::reliable::routing_hash(&packet[..length]);
                let Some(port) = backend(hash, account) else { continue };
                let channel = UdpSocket::bind("127.0.0.1:0")?;
                super::socket::configure(&channel);
                channel.connect(("127.0.0.1", port))?;
                channel.set_nonblocking(true)?;
                routes.insert(
                    address,
                    Route {
                        socket: channel,
                        last: Instant::now(),
                    },
                );
                eprintln!("Encrypted UDP flow routed to its account worker");
            }
            if let Some(route) = routes.get_mut(&address) {
                let _ = route.socket.send(&packet[..length]);
                route.last = Instant::now();
            }
        }
        for (address, route) in &mut routes {
            for _ in 0..128 {
                match route.socket.recv(&mut packet) {
                    Ok(length) => {
                        if length <= 1232 {
                            let _ = socket.send_to(&packet[..length], address);
                            route.last = Instant::now();
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        routes.retain(|_, route| route.last.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(1));
    }
}
