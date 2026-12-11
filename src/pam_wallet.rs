//! Optional PAM bridge for PLM's existing-desktop path, which authenticates
//! without opening a new PAM session. No authentication decision is made here.
use std::{
    ffi::{CStr, c_char, c_void},
    io::Write,
    process::{Command, Stdio},
    ptr,
};
const IGNORE: i32 = 25;
const KEY: &CStr = c"fnrdp_physical_wallet";
struct Password(Vec<u8>);
impl Drop for Password {
    fn drop(&mut self) {
        for byte in &mut self.0 {
            unsafe {
                ptr::write_volatile(byte, 0);
            }
        }
    }
}
#[link(name = "pam")]
unsafe extern "C" {
    fn pam_get_item(pam: *mut c_void, item: i32, value: *mut *const c_void) -> i32;
    fn pam_set_data(
        pam: *mut c_void,
        key: *const c_char,
        value: *mut c_void,
        cleanup: Option<unsafe extern "C" fn(*mut c_void, *mut c_void, i32)>,
    ) -> i32;
    fn pam_get_data(pam: *mut c_void, key: *const c_char, value: *mut *const c_void) -> i32;
    fn geteuid() -> u32;
}
unsafe fn item<'a>(pam: *mut c_void, kind: i32) -> Option<&'a CStr> {
    let mut value = ptr::null();
    if unsafe { pam_get_item(pam, kind, &mut value) } != 0 || value.is_null() {
        return None;
    }
    Some(unsafe { CStr::from_ptr(value.cast()) })
}
unsafe fn account(pam: *mut c_void) -> Option<String> {
    if unsafe { geteuid() } != 0 {
        return None;
    }
    let service = unsafe { item(pam, 1) }?.to_bytes();
    if !matches!(service, b"plasmalogin" | b"sddm")
        || unsafe { item(pam, 4) }.is_some_and(|s| !s.to_bytes().is_empty())
    {
        return None;
    }
    let user = unsafe { item(pam, 2) }?.to_str().ok()?;
    if user.is_empty()
        || user.len() > 32
        || user.starts_with('-')
        || !user
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
        || !std::path::Path::new(&format!("/run/fnrdp-host-{user}/was-remote")).is_file()
    {
        return None;
    }
    Some(user.to_owned())
}
unsafe extern "C" fn cleanup(_: *mut c_void, data: *mut c_void, _: i32) {
    if !data.is_null() {
        drop(unsafe { Box::from_raw(data.cast::<Password>()) });
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pam_sm_authenticate(
    pam: *mut c_void,
    _: i32,
    _: i32,
    _: *const *const c_char,
) -> i32 {
    if unsafe { account(pam) }.is_none() {
        return IGNORE;
    }
    let Some(password) = (unsafe { item(pam, 6) }) else {
        return IGNORE;
    };
    let password = password.to_bytes();
    if !(1..=4096).contains(&password.len()) {
        return IGNORE;
    }
    let data = Box::into_raw(Box::new(Password(password.to_vec())));
    if unsafe { pam_set_data(pam, KEY.as_ptr(), data.cast(), Some(cleanup)) } != 0 {
        drop(unsafe { Box::from_raw(data) });
    }
    IGNORE
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pam_sm_acct_mgmt(
    pam: *mut c_void,
    _: i32,
    _: i32,
    _: *const *const c_char,
) -> i32 {
    let Some(user) = (unsafe { account(pam) }) else {
        return IGNORE;
    };
    let mut data = ptr::null();
    if unsafe { pam_get_data(pam, KEY.as_ptr(), &mut data) } != 0 || data.is_null() {
        return IGNORE;
    }
    let password = unsafe { &*data.cast::<Password>() };
    // The required physical-login hook runs before this optional account hook.
    // Start bounded wallet work in the background; never delay or reject PLM.
    if let Ok(mut child) = Command::new("/usr/bin/timeout")
        .args([
            "--kill-after=1",
            "30",
            "/usr/bin/fnrdp-host",
            "--physical-wallet-login",
            &user,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        if let Some(mut input) = child.stdin.take() {
            let _ = input
                .write_all(&(password.0.len() as u32).to_le_bytes())
                .and_then(|()| input.write_all(&password.0));
        }
    }
    // Remove our copy now; KDE's own PAM module manages its own login token.
    unsafe {
        pam_set_data(pam, KEY.as_ptr(), ptr::null_mut(), None);
    }
    IGNORE
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pam_sm_setcred(
    _: *mut c_void,
    _: i32,
    _: i32,
    _: *const *const c_char,
) -> i32 {
    IGNORE
}
