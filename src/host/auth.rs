//! NLA enrollment stores an NT verifier, never the account password.
//! PAM still checks delegated credentials and current account policy at logon.
use std::{
    ffi::{CString, c_char, c_void},
    io::Read,
    os::unix::fs::PermissionsExt,
    process::Command,
    ptr,
};
struct Secret(String);
impl Drop for Secret {
    fn drop(&mut self) {
        unsafe {
            for byte in self.0.as_bytes_mut() {
                std::ptr::write_volatile(byte, 0);
            }
        }
    }
}
#[repr(C)]
struct Message {
    style: i32,
    text: *const c_char,
}
#[repr(C)]
struct Response {
    text: *mut c_char,
    code: i32,
}
#[repr(C)]
struct Conversation {
    callback: Option<
        unsafe extern "C" fn(i32, *const *const Message, *mut *mut Response, *mut c_void) -> i32,
    >,
    data: *mut c_void,
}
#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start(
        service: *const c_char,
        user: *const c_char,
        conv: *const Conversation,
        handle: *mut *mut c_void,
    ) -> i32;
    fn pam_authenticate(handle: *mut c_void, flags: i32) -> i32;
    fn pam_acct_mgmt(handle: *mut c_void, flags: i32) -> i32;
    pub(super) fn pam_open_session(handle: *mut c_void, flags: i32) -> i32;
    pub(super) fn pam_close_session(handle: *mut c_void, flags: i32) -> i32;
    pub(super) fn pam_putenv(handle: *mut c_void, value: *const c_char) -> i32;
    pub(super) fn pam_getenv(handle: *mut c_void, name: *const c_char) -> *const c_char;
    fn pam_end(handle: *mut c_void, status: i32) -> i32;
}
unsafe extern "C" {
    fn calloc(n: usize, size: usize) -> *mut c_void;
    fn strdup(s: *const c_char) -> *mut c_char;
    fn free(p: *mut c_void);
    fn getuid() -> u32;
    fn geteuid() -> u32;
    fn NTOWFv1A(password: *const c_char, length: u32, hash: *mut u8) -> i32;
}
unsafe extern "C" fn conversation(
    n: i32,
    messages: *const *const Message,
    out: *mut *mut Response,
    data: *mut c_void,
) -> i32 {
    unsafe {
        if !(1..=16).contains(&n) || messages.is_null() || out.is_null() {
            return 19;
        }
        let password = &*data.cast::<CString>();
        let responses = calloc(n as usize, std::mem::size_of::<Response>()).cast::<Response>();
        if responses.is_null() {
            return 5;
        }
        for i in 0..n as usize {
            let msg = *messages.add(i);
            if msg.is_null() {
                free(responses.cast());
                return 19;
            }
            match (*msg).style {
                1 => {
                    (*responses.add(i)).text = strdup(password.as_ptr());
                }
                3 | 4 => {}
                _ => {
                    for j in 0..i {
                        free((*responses.add(j)).text.cast());
                    }
                    free(responses.cast());
                    return 19;
                }
            }
        }
        *out = responses;
        0
    }
}
pub fn check(user: &str, password: &str) -> bool {
    checked("fnrdp-host", user, password, |_| {})
}
pub(super) fn checked(
    service: &str,
    user: &str,
    password: &str,
    accepted: impl FnOnce(*mut c_void),
) -> bool {
    let Ok(service) = CString::new(service) else {
        return false;
    };
    unsafe {
        let Ok(user) = CString::new(user) else {
            return false;
        };
        let Ok(mut password) = CString::new(password) else {
            return false;
        };
        let conv = Conversation {
            callback: Some(conversation),
            data: (&mut password as *mut CString).cast(),
        };
        let mut handle = ptr::null_mut();
        let mut rc = pam_start(service.as_ptr(), user.as_ptr(), &conv, &mut handle);
        if rc == 0 {
            rc = pam_authenticate(handle, 0);
            if rc == 0 {
                rc = pam_acct_mgmt(handle, 0);
            }
            if rc == 0 {
                accepted(handle);
            }
            pam_end(handle, rc);
        }
        let mut bytes = password.into_bytes_with_nul();
        for b in &mut bytes {
            std::ptr::write_volatile(b, 0);
        }
        rc == 0
    }
}
pub fn valid_user(user: &str) -> bool {
    !user.is_empty()
        && user.len() <= 32
        && user
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        && !user.starts_with('-')
}
pub fn account_allowed(user: &str) -> bool {
    unsafe {
        let Ok(user) = CString::new(user) else {
            return false;
        };
        let mut empty = CString::new("").unwrap();
        let conv = Conversation {
            callback: Some(conversation),
            data: (&mut empty as *mut CString).cast(),
        };
        let mut handle = ptr::null_mut();
        let mut rc = pam_start(c"fnrdp-host".as_ptr(), user.as_ptr(), &conv, &mut handle);
        if rc == 0 {
            rc = pam_acct_mgmt(handle, 0);
            pam_end(handle, rc);
        }
        rc == 0
    }
}
fn command(program: &str, args: &[&str]) -> Result<(), String> {
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} failed"))
    }
}
pub fn configure(args: &[String]) -> Result<(), String> {
    if unsafe { geteuid() } != 0 {
        return Err("Administrator authorization is required".into());
    }
    let user = args.get(1).ok_or("Missing account")?;
    if !valid_user(user) {
        return Err("Invalid account".into());
    }
    let uid = Command::new("/usr/bin/id")
        .args(["-u", user])
        .output()
        .map_err(|e| e.to_string())?;
    let uid = String::from_utf8(uid.stdout).map_err(|_| "Invalid account")?;
    let uid = uid.trim();
    if uid.parse::<u32>().map_err(|_| "Unknown account")? < 1000 {
        return Err("Choose a regular desktop account".into());
    }
    if let Ok(caller) = std::env::var("PKEXEC_UID") {
        if caller != uid {
            return Err("You can enable Remote Desktop only for your own account".into());
        }
    }
    if !super::manager::eligible(user) {
        return Err("Choose a local desktop account with a login shell".into());
    }
    let unit = format!("fnrdp-host@{user}.service");
    if args[0] == "--disable" {
        super::manager::save_mode(user, super::manager::Mode::Off)?;
        return command("/usr/bin/systemctl", &["stop", &unit]);
    }
    if matches!(args[0].as_str(), "--enable-tls" | "--enable-legacy") {
        sync_identity()?;
        let mode = if args[0] == "--enable-legacy" { super::manager::Mode::Legacy } else { super::manager::Mode::Tls };
        if mode == super::manager::Mode::Legacy {
            sync_legacy_identity()?;
        }
        super::manager::save_mode(user, mode)?;
        let _ = std::fs::remove_file(format!("/etc/fnrdp-host/{user}.sam"));
        return enable_host(&unit);
    }
    if !matches!(args[0].as_str(), "--enable" | "--enable-nla") {
        return Err("Unknown operation".into());
    }
    let mut password = Secret(String::new());
    std::io::stdin()
        .take(4097)
        .read_to_string(&mut password.0)
        .map_err(|e| e.to_string())?;
    let password = password.0.trim_end_matches(['\r', '\n']);
    if password.is_empty() || password.len() > 4096 || !check(user, password) {
        return Err("The account password was not accepted".into());
    }
    let p = CString::new(password).map_err(|_| "Invalid password")?;
    let mut hash = [0u8; 16];
    let hashed = unsafe { NTOWFv1A(p.as_ptr(), password.len() as u32, hash.as_mut_ptr()) };
    let mut bytes = p.into_bytes_with_nul();
    for byte in &mut bytes {
        unsafe {
            std::ptr::write_volatile(byte, 0);
        }
    }
    if hashed == 0 {
        return Err("Cannot create the NLA verifier".into());
    }
    std::fs::create_dir_all("/etc/fnrdp-host").map_err(|e| e.to_string())?;
    std::fs::set_permissions("/etc/fnrdp-host", std::fs::Permissions::from_mode(0o700))
        .map_err(|e| e.to_string())?;
    let path = format!("/etc/fnrdp-host/{user}.sam");
    let hash_text = Secret(hash.iter().map(|b| format!("{b:02X}")).collect::<String>());
    crate::crypto::erase(&mut hash);
    // WinPR SAM uses user:domain:LM hash:NT hash; no Unix shadow data is copied.
    let record = Secret(format!("{user}:::{}:::\n", hash_text.0));
    crate::storage::atomic_write(std::path::Path::new(&path), record.0.as_bytes(), true)?;
    sync_identity()?;
    super::manager::save_mode(user, super::manager::Mode::Nla)?;
    enable_host(&unit)?;
    println!("NLA credentials updated for {user}.");
    Ok(())
}
fn enable_host(unit: &str) -> Result<(), String> {
    super::seat::sync_login_hook(true)?;
    command("/usr/bin/systemctl", &["daemon-reload"])?;
    command(
        "/usr/bin/systemctl",
        &["enable", "--now", "fnrdp-host.service"],
    )?;
    command("/usr/bin/systemctl", &["restart", unit])
}
pub fn sync_identity() -> Result<(), String> {
    if unsafe { geteuid() } != 0 {
        return Err("Host identity maintenance requires administrator authorization".into());
    }
    let directory = std::path::Path::new("/etc/fnrdp-host");
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| e.to_string())?;
    let mut accounts = Vec::new();
    for item in std::fs::read_dir(directory)
        .map_err(|e| e.to_string())?
        .flatten()
    {
        let name = item.file_name();
        let Some(user) = name
            .to_str()
            .and_then(|n| n.strip_suffix(".sam"))
            .filter(|u| valid_user(u))
        else {
            continue;
        };
        let Ok(id) = Command::new("/usr/bin/id").args(["-u", user]).output() else {
            continue;
        };
        let Some(uid) = String::from_utf8_lossy(&id.stdout)
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|uid| *uid >= 1000)
        else {
            continue;
        };
        if directory.join(format!("{user}.key")).is_file()
            && directory.join(format!("{user}.crt")).is_file()
        {
            accounts.push((uid, user.to_owned()));
        }
    }
    accounts.sort();
    if !directory.join("server.key").exists() {
        if let Some((_, first)) = accounts.first() {
            for suffix in ["key", "crt"] {
                std::fs::copy(
                    directory.join(format!("{first}.{suffix}")),
                    directory.join(format!("server.{suffix}")),
                )
                .map_err(|e| e.to_string())?;
            }
        } else {
            command(
                "/usr/bin/openssl",
                &[
                    "req",
                    "-x509",
                    "-newkey",
                    "rsa:3072",
                    "-nodes",
                    "-keyout",
                    "/etc/fnrdp-host/server.key",
                    "-out",
                    "/etc/fnrdp-host/server.crt",
                    "-days",
                    "365",
                    "-subj",
                    "/CN=FNRDP Host",
                ],
            )?;
        }
    }
    // A single machine presents one TLS identity, regardless of which account
    // the untrusted routing hint selected. Keep the existing main user's key.
    for suffix in ["key", "crt"] {
        let common = directory.join(format!("server.{suffix}"));
        std::fs::set_permissions(&common, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
        for (_, user) in &accounts {
            let destination = directory.join(format!("{user}.{suffix}"));
            let temporary = destination.with_extension(format!("{suffix}.tmp"));
            std::fs::copy(&common, &temporary).map_err(|e| e.to_string())?;
            std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600))
                .map_err(|e| e.to_string())?;
            std::fs::rename(temporary, destination).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
fn sync_legacy_identity() -> Result<(), String> {
    // FreeRDP's Standard RDP certificate format requires RSA 2048. Keep this
    // identity separate so enabling compatibility never replaces the machine's
    // existing TLS certificate or reduces the default TLS key size.
    let directory = std::path::Path::new("/etc/fnrdp-host");
    let key = directory.join("legacy.key");
    let certificate = directory.join("legacy.crt");
    if !key.is_file() || !certificate.is_file() {
        let temporary = directory.join(format!("legacy-{}", std::process::id()));
        std::fs::create_dir(&temporary).map_err(|e| e.to_string())?;
        let result: Result<(), String> = (|| {
            command("/usr/bin/openssl", &[
                "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                "-keyout", temporary.join("key").to_str().ok_or("Invalid key path")?,
                "-out", temporary.join("certificate").to_str().ok_or("Invalid certificate path")?,
                "-days", "365", "-subj", "/CN=FNRDP Host (Legacy RDP)",
            ])?;
            for (source, destination) in [("key", &key), ("certificate", &certificate)] {
                std::fs::set_permissions(temporary.join(source), std::fs::Permissions::from_mode(0o600))
                    .map_err(|e| e.to_string())?;
                std::fs::rename(temporary.join(source), destination).map_err(|e| e.to_string())?;
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(temporary);
        result?;
    }
    Ok(())
}
pub fn uid() -> u32 {
    unsafe { getuid() }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_accounts() {
        for name in ["root/../../x", "-evil", "a\nb", "", "mai.service;reboot"] {
            assert!(!valid_user(name));
        }
        assert!(valid_user("mai"));
    }
}
