//! Local account discovery and explicit per-account authentication policy.
//! No passwords, shadow records or network input are consumed by this service.
use super::auth;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    process::Command,
    thread,
    time::Duration,
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Tls,
    Nla,
    Legacy,
    Off,
}
impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Tls => "tls",
            Self::Nla => "nla",
            Self::Legacy => "legacy",
            Self::Off => "off",
        }
    }
    pub fn accepts(self, protocol: u32) -> bool {
        matches!((self, protocol), (Self::Tls, 1) | (Self::Nla, 2) | (Self::Legacy, 0 | 1))
    }
    pub fn password_signin(self) -> bool {
        matches!(self, Self::Tls | Self::Legacy)
    }
}
fn parse_mode(text: &str) -> Mode {
    match text.trim() {
        "tls" => Mode::Tls,
        "nla" => Mode::Nla,
        "legacy" => Mode::Legacy,
        _ => Mode::Off,
    }
}
pub fn own_mode() -> Mode {
    match crate::settings::load() {
        Ok(settings) if settings["host/enabled"] == crate::json::J::Bool(false) => Mode::Off,
        Ok(settings) => {
            if settings.has("host/authentication") {
                parse_mode(settings["host/authentication"].str())
            } else {
                Mode::Tls
            }
        }
        Err(_) => Mode::Off,
    }
}
fn as_account(user: &str, operation: &str, value: Option<&str>) -> Result<String, String> {
    let passwd = fs::read_to_string("/etc/passwd").map_err(|e| e.to_string())?;
    let row = passwd
        .lines()
        .find(|line| line.split(':').next() == Some(user))
        .ok_or("Unknown local account")?;
    let fields = row.split(':').collect::<Vec<_>>();
    if fields.len() != 7 {
        return Err("Invalid local account".into());
    }
    let mut command = Command::new("/usr/bin/setpriv");
    command.args([
        "--reuid",
        user,
        "--regid",
        fields[3],
        "--init-groups",
        "--reset-env",
        "/usr/bin/fnrdp-host",
        operation,
    ]);
    if let Some(value) = value {
        command.arg(value);
    }
    let output = command.output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err("Could not access the account's fnrdp.conf".into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().into())
}
pub fn mode(user: &str) -> Mode {
    if !auth::valid_user(user) {
        return Mode::Off;
    }
    if auth::uid() == 0 {
        as_account(user, "--read-host-mode", None)
            .map(|s| parse_mode(&s))
            .unwrap_or(Mode::Off)
    } else {
        own_mode()
    }
}
fn accounts_from(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let f = line.split(':').collect::<Vec<_>>();
            if f.len() != 7 || !auth::valid_user(f[0]) {
                return None;
            }
            let uid = f[2].parse::<u32>().ok()?;
            let shell = f[6];
            ((1000..60000).contains(&uid)
                && shell.starts_with('/')
                && !shell.ends_with("/nologin")
                && !shell.ends_with("/false")
                && f[5].starts_with('/'))
            .then(|| f[0].to_owned())
        })
        .collect()
}
pub(super) fn accounts() -> Result<Vec<String>, String> {
    fs::read_to_string("/etc/passwd")
        .map(|s| accounts_from(&s))
        .map_err(|e| e.to_string())
}
pub fn eligible(user: &str) -> bool {
    accounts().is_ok_and(|a| a.iter().any(|u| u == user))
}
pub(super) fn atomic(path: &std::path::Path, value: &str, permissions: u32) -> Result<(), String> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(permissions)
        .custom_flags(0x20000)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    file.set_permissions(fs::Permissions::from_mode(permissions))
        .map_err(|e| e.to_string())?;
    let result = (|| {
        file.write_all(value.as_bytes())?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result.map_err(|e| e.to_string())
}
pub fn prepare_unit(user: &str, mode: Mode) -> Result<(), String> {
    if !eligible(user) {
        return Err("A local desktop account is required".into());
    }
    let directory = format!("/etc/systemd/system/fnrdp-host@{user}.service.d");
    fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o755))
        .map_err(|e| e.to_string())?;
    let override_path = std::path::Path::new(&directory).join("10-authentication.conf");
    atomic(&override_path, &unit_settings(user, mode), 0o644)
}
fn unit_settings(user: &str, mode: Mode) -> String {
    if mode == Mode::Nla {
        format!("[Service]\nLoadCredential=sam:/etc/fnrdp-host/{user}.sam\n")
    } else if mode == Mode::Legacy {
        // Override the template's TLS identity only for explicitly opted-in
        // accounts. Standard RDP needs RSA 2048; ordinary TLS keeps its identity.
        "[Service]\nLoadCredential=\nLoadCredential=key:/etc/fnrdp-host/legacy.key\nLoadCredential=certificate:/etc/fnrdp-host/legacy.crt\n".into()
    } else {
        "[Service]\n# Password sign-in authenticates the current Linux password through PAM.\n".into()
    }
}
pub fn save_mode(user: &str, mode: Mode) -> Result<(), String> {
    prepare_unit(user, mode)?;
    as_account(user, "--save-host-mode", Some(mode.name()))?;
    Ok(())
}
pub fn settings(user: &str) -> Result<(), String> {
    if !eligible(user) {
        return Err("A local desktop account is required".into());
    }
    let hosting = Command::new("/usr/bin/systemctl")
        .args(["is-active", "--quiet", "fnrdp-host.service"])
        .status()
        .is_ok_and(|s| s.success());
    let active = hosting
        && mode(user) != Mode::Off
        && Command::new("/usr/bin/systemctl")
            .args([
                "is-active",
                "--quiet",
                &format!("fnrdp-host@{user}.service"),
            ])
            .status()
            .is_ok_and(|s| s.success());
    use crate::json::Json;
    use super::listener_settings;
    let port = listener_settings::configured_port(user)?;
    println!("{}", Json::obj([
        ("mode", mode(user).name().into()),
        ("active", active.into()),
        ("hosting", hosting.into()),
        ("port", port.map(|port| port.to_string()).unwrap_or_default().into()),
        ("defaultPort", listener_settings::DEFAULT_PORT.to_string().into()),
        ("addresses", Json::Array(listener_settings::addresses(port))),
    ]).encode());
    Ok(())
}
pub fn run() -> Result<(), String> {
    if auth::uid() != 0 {
        return Err("Account discovery requires its system service".into());
    }
    auth::sync_identity()?;
    let mut known = BTreeMap::new();
    loop {
        let mut desired = BTreeMap::new();
        for user in accounts()? {
            desired.insert(user.clone(), mode(&user));
        }
        let mut pending = Vec::new();
        for (user, mode) in &desired {
            if known.get(user) == Some(mode) {
                continue;
            }
            if let Err(error) = prepare_unit(user, *mode) {
                eprintln!("Account configuration: {error}");
                continue;
            }
            let operation = if *mode == Mode::Off {
                "stop"
            } else if known.contains_key(user) {
                "restart"
            } else {
                "start"
            };
            pending.push((user.clone(), *mode, operation));
        }
        // Prepare the entire account set before one systemd reload. Reloading
        // per account made restart readiness depend on alphabetical order and
        // left early reconnects reaching unrelated workers.
        if !pending.is_empty() {
            let _ = Command::new("/usr/bin/systemctl")
                .arg("daemon-reload")
                .status();
        }
        for (user, mode, operation) in pending {
            let status = Command::new("/usr/bin/systemctl")
                .args([operation, &format!("fnrdp-host@{user}.service")])
                .status();
            if status.is_ok_and(|s| s.success()) {
                known.insert(user, mode);
            }
        }
        let removed = known
            .keys()
            .filter(|u| !desired.contains_key(*u))
            .cloned()
            .collect::<Vec<_>>();
        for user in removed {
            let _ = Command::new("/usr/bin/systemctl")
                .args(["stop", &format!("fnrdp-host@{user}.service")])
                .status();
            known.remove(&user);
        }
        thread::sleep(Duration::from_secs(3));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_local_desktop_accounts_are_discovered() {
        let text = "root:x:0:0::/root:/bin/bash\nsy:x:1001:1001::/home/sy:/bin/bash\nservice:x:1002:1002::/var/empty:/usr/bin/nologin\nfalse:x:1003:1003::/home/false:/bin/false\nnobody:x:65534:65534::/:/bin/bash\nbroken\n";
        assert_eq!(accounts_from(text), ["sy"]);
    }
    #[test]
    fn authentication_modes_do_not_silently_downgrade() {
        assert!(unit_settings("sy", Mode::Legacy).contains("LoadCredential=\n"));
        assert!(unit_settings("sy", Mode::Legacy).contains("legacy.crt"));
        assert!(!unit_settings("sy", Mode::Tls).contains("legacy"));
        assert!(!unit_settings("sy", Mode::Nla).contains("legacy"));
        assert!(Mode::Tls.accepts(1));
        assert!(Mode::Nla.accepts(2));
        assert!(Mode::Legacy.accepts(0));
        assert!(Mode::Legacy.accepts(1));
        assert!(!Mode::Legacy.accepts(2));
        assert!(!Mode::Legacy.accepts(8));
        assert!(Mode::Legacy.password_signin());
        assert_eq!(parse_mode("legacy"), Mode::Legacy);
        for protocol in [0, 2, 8] {
            assert!(!Mode::Tls.accepts(protocol));
        }
        for protocol in [0, 1, 8] {
            assert!(!Mode::Nla.accepts(protocol));
        }
        for protocol in [0, 1, 2, 8] {
            assert!(!Mode::Off.accepts(protocol));
        }
        assert_eq!(parse_mode("invalid"), Mode::Off);
    }
}
