use std::{
    collections::BTreeSet,
    fs, io,
    net::{IpAddr, SocketAddr, TcpListener},
    process::Command,
};

pub(crate) const DEFAULT_PORT: u16 = 3389;

fn parse_port(text: &str) -> Result<Option<u16>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse::<u16>()
        .ok()
        .filter(|port| *port >= 1024 && text.bytes().all(|byte| byte.is_ascii_digit()))
        .map(Some)
        .ok_or_else(|| "Enter a port between 1024 and 65535.".into())
}

fn config(user: &str) -> std::path::PathBuf {
    format!("/etc/systemd/system/fnrdp-host@{user}.service.d/20-listener-port.conf").into()
}

pub(super) fn configured_port(user: &str) -> Result<Option<u16>, String> {
    match fs::read_to_string(config(user)) {
        Ok(text) => parse_port(
            text.lines()
                .find_map(|line| line.strip_prefix("Environment=FNRDP_ACCOUNT_PORT="))
                .unwrap_or_default(),
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

pub(super) fn bind(port: u16) -> io::Result<TcpListener> {
    TcpListener::bind(("::", port)).or_else(|error| match error.raw_os_error() {
        Some(97 | 99) => TcpListener::bind(("0.0.0.0", port)),
        _ => Err(error),
    })
}

pub(super) fn configure(user: &str) -> Result<(), String> {
    use std::io::Read;
    let mut text = String::new();
    io::stdin()
        .take(32)
        .read_to_string(&mut text)
        .map_err(|error| error.to_string())?;
    let next = parse_port(&text)?.filter(|port| *port != DEFAULT_PORT);
    let path = config(user);
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let _lock =
        crate::storage::Lock::acquire(std::path::Path::new("/etc/fnrdp-host/listener-port"))
            .map_err(|_| "Another listener port update is in progress")?;
    let previous = configured_port(user)?;
    if previous == next {
        return Ok(());
    }
    if let Some(port) = next {
        for other in super::manager::accounts()? {
            if other != user && configured_port(&other)? == Some(port) {
                return Err("That port is already assigned to another account.".into());
            }
        }
        bind(port).map_err(|error| format!("Cannot open this account's RDP port: {error}"))?;
        crate::transport::broker::bind(port).map_err(|error| format!("Cannot open this account's UDP port: {error}"))?;
    }
    save(&path, next)?;
    if let Err(error) = refresh(user) {
        save(&path, previous)?;
        refresh(user)?;
        return Err(error);
    }
    Ok(())
}

fn save(path: &std::path::Path, port: Option<u16>) -> Result<(), String> {
    let value = match port {
        Some(port) => format!("[Service]\nEnvironment=FNRDP_ACCOUNT_PORT={port}\n"),
        None => "[Service]\nUnsetEnvironment=FNRDP_ACCOUNT_PORT\n".into(),
    };
    super::manager::atomic(path, &value, 0o644)
}

fn refresh(user: &str) -> Result<(), String> {
    super::auth::command("/usr/bin/systemctl", &["daemon-reload"])?;
    super::auth::command(
        "/usr/bin/systemctl",
        &["try-restart", &format!("fnrdp-host@{user}.service")],
    )
}

pub(super) fn notify_ready() -> Result<(), String> {
    use std::os::{
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixDatagram},
    };
    let Some(notify) = std::env::var_os("NOTIFY_SOCKET") else {
        return Ok(());
    };
    let address = if let Some(name) = notify.as_encoded_bytes().strip_prefix(b"@") {
        SocketAddr::from_abstract_name(name)
    } else {
        SocketAddr::from_pathname(notify)
    }
    .map_err(|error| error.to_string())?;
    UnixDatagram::unbound()
        .and_then(|socket| socket.send_to_addr(b"READY=1", &address))
        .map(|_| ())
        .map_err(|error| error.to_string())
}

pub(super) fn addresses(port: Option<u16>) -> Vec<crate::json::Json> {
    let Ok(output) = Command::new("ip")
        .args(["-o", "address", "show", "up", "scope", "global"])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let mut seen = BTreeSet::new();
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| {
            !line
                .split_whitespace()
                .any(|word| matches!(word, "tentative" | "dadfailed"))
        })
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let interface = fields.nth(1)?.split('@').next()?;
            let address = fields.nth(1)?.split('/').next()?.parse::<IpAddr>().ok()?;
            Some((interface_rank(interface), address))
        })
        .filter(|(_, address)| match address {
            IpAddr::V4(ip) => !ip.is_link_local() && !ip.is_loopback() && !ip.is_unspecified(),
            IpAddr::V6(ip) => {
                !ip.is_unicast_link_local() && !ip.is_loopback() && !ip.is_unspecified()
            }
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|(_, ip)| {
            seen.insert(ip).then(|| match port {
                Some(port) => SocketAddr::new(ip, port).to_string().into(),
                None => ip.to_string().into(),
            })
        })
        .collect()
}

fn interface_rank(interface: &str) -> u8 {
    let path = std::path::Path::new("/sys/class/net").join(interface);
    if path.join("bridge").is_dir() {
        2
    } else if path
        .canonicalize()
        .is_ok_and(|device| !device.starts_with("/sys/devices/virtual"))
    {
        0
    } else {
        1
    }
}
