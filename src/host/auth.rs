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
pub(super) fn command(program: &str, args: &[&str]) -> Result<(), String> {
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
    if args[0] == "--set-port" {
        return super::listener_settings::configure(user);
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
    let _identity_lock = crate::storage::Lock::acquire(&directory.join("identity"))
        .map_err(|_| "Another host identity update is in progress")?;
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
    if !directory.join("server.key").exists()
        && let Some((_, first)) = accounts.first()
    {
        for suffix in ["key", "crt"] {
            std::fs::copy(
                directory.join(format!("{first}.{suffix}")),
                directory.join(format!("server.{suffix}")),
            )
            .map_err(|e| e.to_string())?;
        }
    }
    maintain_certificate(directory, "server", 3072, "/CN=FNRDP Host")?;
    if directory.join("legacy.key").exists() || directory.join("legacy.crt").exists() {
        sync_legacy_identity()?;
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
    let _identity_lock = crate::storage::Lock::acquire(&directory.join("legacy-identity"))
        .map_err(|_| "Another legacy host identity update is in progress")?;
    maintain_certificate(directory, "legacy", 2048, "/CN=FNRDP Host (Legacy RDP)")
}
// Check at host startup/enrollment. Keep healthy certificates byte-for-byte;
// renew near expiry with the same key so routine updates do not rotate keys.
fn maintain_certificate(
    directory: &std::path::Path,
    name: &str,
    bits: u32,
    subject: &str,
) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    let key = directory.join(format!("{name}.key"));
    let certificate = directory.join(format!("{name}.crt"));
    let public_key = Command::new("/usr/bin/openssl")
        .args(["pkey", "-pubout", "-in"])
        .arg(&key)
        .output()
        .map_err(|e| e.to_string())?;
    let public_certificate = Command::new("/usr/bin/openssl")
        .args(["x509", "-pubkey", "-noout", "-in"])
        .arg(&certificate)
        .output()
        .map_err(|e| e.to_string())?;
    let current = Command::new("/usr/bin/openssl")
        .args(["x509", "-noout", "-checkend", "2592000", "-in"])
        .arg(&certificate)
        .output()
        .map_err(|e| e.to_string())?;
    if public_key.status.success()
        && public_certificate.status.success()
        && public_key.stdout == public_certificate.stdout
        && current.status.success()
    {
        return Ok(());
    }
    let temporary = directory.join(format!(
        ".certificate-{}-{}",
        std::process::id(),
        crate::crypto::hex(&crate::crypto::random::<8>()?)
    ));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&temporary)
        .map_err(|e| e.to_string())?;
    let result = (|| {
        let new_key = temporary.join("key");
        let new_certificate = temporary.join("certificate");
        let mut request = Command::new("/usr/bin/openssl");
        request.args(["req", "-x509", "-new", "-days", "3650", "-subj", subject]);
        if key.is_file() {
            request.arg("-key").arg(&key);
        } else {
            request
                .args(["-newkey", &format!("rsa:{bits}"), "-noenc", "-keyout"])
                .arg(&new_key);
        }
        let output = request
            .arg("-out")
            .arg(&new_certificate)
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "Could not maintain the host certificate: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        for path in [&new_key, &new_certificate]
            .into_iter()
            .filter(|p| p.exists())
        {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .map_err(|e| e.to_string())?;
            std::fs::File::open(path)
                .and_then(|f| f.sync_all())
                .map_err(|e| e.to_string())?;
        }
        if new_key.exists() {
            std::fs::rename(&new_key, &key).map_err(|e| e.to_string())?;
        }
        std::fs::rename(&new_certificate, &certificate).map_err(|e| e.to_string())?;
        std::fs::File::open(directory)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())
    })();
    let _ = std::fs::remove_dir_all(temporary);
    result
}
pub fn uid() -> u32 {
    unsafe { getuid() }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn certificate_renewal_keeps_healthy_identities_and_reuses_existing_keys() {
        use std::os::unix::fs::DirBuilderExt;
        let directory = std::env::temp_dir().join(format!(
            "fnrdp-cert-test-{}-{}",
            std::process::id(),
            crate::crypto::hex(&crate::crypto::random::<8>().unwrap())
        ));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(directory.clone());
        maintain_certificate(&directory, "server", 2048, "/CN=FNRDP test").unwrap();
        let key = directory.join("server.key");
        let certificate = directory.join("server.crt");
        let original_key = std::fs::read(&key).unwrap();
        let original_certificate = std::fs::read(&certificate).unwrap();
        assert!(
            Command::new("/usr/bin/openssl")
                .args(["x509", "-noout", "-checkend", "300000000", "-in"])
                .arg(&certificate)
                .output()
                .unwrap()
                .status
                .success()
        );
        for path in [&key, &certificate] {
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        maintain_certificate(&directory, "server", 2048, "/CN=FNRDP test").unwrap();
        assert_eq!(std::fs::read(&key).unwrap(), original_key);
        assert_eq!(std::fs::read(&certificate).unwrap(), original_certificate);
        assert!(
            Command::new("/usr/bin/openssl")
                .args(["req", "-x509", "-new", "-key"])
                .arg(&key)
                .args(["-out"])
                .arg(&certificate)
                .args(["-days", "1", "-subj", "/CN=FNRDP test"])
                .output()
                .unwrap()
                .status
                .success()
        );
        let short_certificate = std::fs::read(&certificate).unwrap();
        maintain_certificate(&directory, "server", 2048, "/CN=FNRDP test").unwrap();
        assert_eq!(std::fs::read(&key).unwrap(), original_key);
        assert_ne!(std::fs::read(&certificate).unwrap(), short_certificate);
        assert!(
            Command::new("/usr/bin/openssl")
                .args(["x509", "-noout", "-checkend", "300000000", "-in"])
                .arg(&certificate)
                .output()
                .unwrap()
                .status
                .success()
        );
        std::fs::remove_file(&certificate).unwrap();
        maintain_certificate(&directory, "server", 2048, "/CN=FNRDP test").unwrap();
        assert_eq!(std::fs::read(&key).unwrap(), original_key);
        let repaired_certificate = std::fs::read(&certificate).unwrap();
        std::fs::write(&key, b"broken key").unwrap();
        assert!(maintain_certificate(&directory, "server", 2048, "/CN=FNRDP test").is_err());
        assert_eq!(std::fs::read(&certificate).unwrap(), repaired_certificate);
        assert_eq!(std::fs::read(&key).unwrap(), b"broken key");
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 2);
    }
    #[test]
    fn restrict_accounts() {
        for name in ["root/../../x", "-evil", "a\nb", "", "mai.service;reboot"] {
            assert!(!valid_user(name));
        }
        assert!(valid_user("mai"));
    }
}
