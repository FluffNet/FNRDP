//! KWallet service protocol over system libdbus. No KDE installation paths.
//! One private connection preserves the application's wallet handle and identity.
use crate::{json::J, rdp::abi::DbusIter};
use std::{
    collections::BTreeMap,
    ffi::{CStr, CString, c_char, c_void},
    sync::{Mutex, OnceLock},
};
#[link(name = "dbus-1")]
unsafe extern "C" {
    fn dbus_threads_init_default() -> i32;
    fn dbus_bus_get_private(kind: i32, error: *mut c_void) -> *mut c_void;
    fn dbus_connection_set_exit_on_disconnect(connection: *mut c_void, enabled: i32);
    fn dbus_connection_close(connection: *mut c_void);
    fn dbus_connection_unref(connection: *mut c_void);
    fn dbus_connection_get_is_connected(connection: *mut c_void) -> i32;
    fn dbus_message_new_method_call(
        destination: *const c_char,
        path: *const c_char,
        interface: *const c_char,
        method: *const c_char,
    ) -> *mut c_void;
    fn dbus_message_unref(message: *mut c_void);
    fn dbus_message_get_type(message: *mut c_void) -> i32;
    fn dbus_message_iter_init_append(message: *mut c_void, iter: *mut DbusIter);
    fn dbus_message_iter_append_basic(iter: *mut DbusIter, kind: i32, value: *const c_void) -> i32;
    fn dbus_connection_send_with_reply_and_block(
        connection: *mut c_void,
        message: *mut c_void,
        timeout: i32,
        error: *mut c_void,
    ) -> *mut c_void;
    fn dbus_message_iter_init(message: *mut c_void, iter: *mut DbusIter) -> i32;
    fn dbus_message_iter_get_arg_type(iter: *mut DbusIter) -> i32;
    fn dbus_message_iter_get_basic(iter: *mut DbusIter, value: *mut c_void);
    fn dbus_message_iter_next(iter: *mut DbusIter) -> i32;
    fn dbus_message_iter_recurse(iter: *mut DbusIter, child: *mut DbusIter);
}
struct Message(*mut c_void);
impl Drop for Message {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { dbus_message_unref(self.0) }
        }
    }
}
enum Arg<'a> {
    Text(&'a str),
    Int(i32),
    Long(i64),
}
struct Bus {
    connection: *mut c_void,
    handles: BTreeMap<String, i32>,
}
// The mutex serializes every libdbus call and the connection is thread-initialized.
unsafe impl Send for Bus {}
impl Drop for Bus {
    fn drop(&mut self) {
        unsafe {
            dbus_connection_close(self.connection);
            dbus_connection_unref(self.connection)
        }
    }
}
fn bus() -> Result<std::sync::MutexGuard<'static, Option<Bus>>, String> {
    static BUS: OnceLock<Mutex<Option<Bus>>> = OnceLock::new();
    bus_for(&BUS)
}
fn bus_for(
    slot: &'static OnceLock<Mutex<Option<Bus>>>,
) -> Result<std::sync::MutexGuard<'static, Option<Bus>>, String> {
    let mut guard = slot
        .get_or_init(|| {
            unsafe {
                dbus_threads_init_default();
            }
            Mutex::new(None)
        })
        .lock()
        .map_err(|_| "Wallet service unavailable.")?;
    if guard
        .as_ref()
        .is_some_and(|b| unsafe { dbus_connection_get_is_connected(b.connection) } == 0)
    {
        *guard = None;
    }
    if guard.is_none() {
        let connection = unsafe { dbus_bus_get_private(0, std::ptr::null_mut()) };
        if connection.is_null() {
            return Err("Wallet service unavailable.".into());
        }
        unsafe { dbus_connection_set_exit_on_disconnect(connection, 0) };
        *guard = Some(Bus {
            connection,
            handles: BTreeMap::new(),
        });
    }
    Ok(guard)
}
unsafe fn value(iter: &mut DbusIter) -> Result<J, String> {
    let kind = unsafe { dbus_message_iter_get_arg_type(iter) };
    Ok(match kind {
        115 => {
            let mut ptr = std::ptr::null::<c_char>();
            unsafe { dbus_message_iter_get_basic(iter, (&mut ptr as *mut *const c_char).cast()) };
            if ptr.is_null() {
                return Err("Invalid wallet reply.".into());
            }
            unsafe { CStr::from_ptr(ptr) }
                .to_str()
                .map_err(|_| "Invalid wallet reply encoding.")?
                .into()
        }
        105 => {
            let mut v = 0i32;
            unsafe { dbus_message_iter_get_basic(iter, (&mut v as *mut i32).cast()) };
            v.into()
        }
        98 => {
            let mut v = 0u32;
            unsafe { dbus_message_iter_get_basic(iter, (&mut v as *mut u32).cast()) };
            (v != 0).into()
        }
        97 => {
            let mut child: DbusIter = unsafe { std::mem::zeroed() };
            unsafe { dbus_message_iter_recurse(iter, &mut child) };
            let mut values = Vec::new();
            while unsafe { dbus_message_iter_get_arg_type(&mut child) } != 0 {
                if values.len() > 1024 {
                    return Err("Wallet reply too large.".into());
                }
                values.push(unsafe { value(&mut child) }?);
                unsafe {
                    dbus_message_iter_next(&mut child);
                }
            }
            J::Array(values)
        }
        _ => return Err("Unsupported wallet service reply.".into()),
    })
}
impl Bus {
    fn call(&mut self, method: &str, args: &[Arg], timeout: i32) -> Result<J, String> {
        self.call_service(
            c"org.kde.kwalletd6",
            c"/modules/kwalletd6",
            c"org.kde.KWallet",
            method,
            args,
            timeout,
        )
    }
    fn call_service(
        &mut self,
        destination: &CStr,
        path: &CStr,
        interface: &CStr,
        method: &str,
        args: &[Arg],
        timeout: i32,
    ) -> Result<J, String> {
        let reply = self.exchange(destination, path, interface, method, args, timeout)?;
        let mut iter: DbusIter = unsafe { std::mem::zeroed() };
        if unsafe { dbus_message_iter_init(reply.0, &mut iter) } == 0 {
            return Ok(J::Null);
        }
        unsafe { value(&mut iter) }
    }
    fn exchange(
        &mut self,
        destination: &CStr,
        path: &CStr,
        interface: &CStr,
        method: &str,
        args: &[Arg],
        timeout: i32,
    ) -> Result<Message, String> {
        let method = CString::new(method).map_err(|_| "Invalid wallet method.")?;
        let request = Message(unsafe {
            dbus_message_new_method_call(
                destination.as_ptr(),
                path.as_ptr(),
                interface.as_ptr(),
                method.as_ptr(),
            )
        });
        if request.0.is_null() {
            return Err("Wallet request failed.".into());
        }
        let mut iter: DbusIter = unsafe { std::mem::zeroed() };
        unsafe { dbus_message_iter_init_append(request.0, &mut iter) };
        for arg in args {
            let ok = match arg {
                Arg::Text(v) => {
                    let v = CString::new(*v).map_err(|_| "Invalid wallet value.")?;
                    let ptr = v.as_ptr();
                    unsafe {
                        dbus_message_iter_append_basic(
                            &mut iter,
                            115,
                            (&ptr as *const *const c_char).cast(),
                        )
                    }
                }
                Arg::Int(v) => unsafe {
                    dbus_message_iter_append_basic(&mut iter, 105, (v as *const i32).cast())
                },
                Arg::Long(v) => unsafe {
                    dbus_message_iter_append_basic(&mut iter, 120, (v as *const i64).cast())
                },
            };
            if ok == 0 {
                return Err("Wallet request allocation failed.".into());
            }
        }
        let reply = Message(unsafe {
            dbus_connection_send_with_reply_and_block(
                self.connection,
                request.0,
                timeout,
                std::ptr::null_mut(),
            )
        });
        if reply.0.is_null() {
            return Err("Wallet service unavailable or access denied.".into());
        }
        if unsafe { dbus_message_get_type(reply.0) } == 3 {
            return Err("Wallet service rejected the request.".into());
        }
        Ok(reply)
    }
    fn contains(&mut self, wallet: &str, key: &str) -> bool {
        !wallet.is_empty()
            && !key.is_empty()
            && self
                .call(
                    "keyDoesNotExist",
                    &[Arg::Text(wallet), Arg::Text("FNRDP"), Arg::Text(key)],
                    1000,
                )
                .is_ok_and(|v| !v.bool())
    }
    fn probe(&mut self, wallet: &str, key: &str) -> J {
        let enabled = self.call("isEnabled", &[], 1000).is_ok_and(|v| v.bool());
        let names = if enabled {
            self.call("wallets", &[], 1000).unwrap_or(J::Array(vec![]))
        } else {
            J::Array(vec![])
        };
        let preferred = if enabled {
            self.call("networkWallet", &[], 1000).unwrap_or(J::Null)
        } else {
            J::Null
        };
        J::obj([
            ("names", names),
            ("preferred", preferred),
            ("found", self.contains(wallet, key).into()),
        ])
    }
    fn perform(&mut self, request: &J) -> Result<J, String> {
        let wallet = request["wallet"].str();
        let key = request["key"].str();
        if wallet.is_empty() {
            return Err("No wallet is available.".into());
        }
        let mut handle = self.handles.get(wallet).copied().unwrap_or(-1);
        if handle < 0 || !self.call("isOpen", &[Arg::Int(handle)], 1000)?.bool() {
            handle = self
                .call(
                    "open",
                    &[
                        Arg::Text(wallet),
                        Arg::Long(request["window"].int()),
                        Arg::Text("FNRDP"),
                    ],
                    45000,
                )?
                .int() as i32;
            if handle < 0 {
                return Err("Wallet access cancelled.".into());
            }
            self.handles.insert(wallet.into(), handle);
        }
        let folder = [Arg::Int(handle), Arg::Text("FNRDP"), Arg::Text("FNRDP")];
        let entry = [
            Arg::Int(handle),
            Arg::Text("FNRDP"),
            Arg::Text(key),
            Arg::Text("FNRDP"),
        ];
        let has_folder = self.call("hasFolder", &folder, 1000)?.bool();
        let mut password = J::Null;
        let success = match request["kind"].str() {
            "load" => {
                if has_folder && self.call("hasEntry", &entry, 1000)?.bool() {
                    password = self.call("readPassword", &entry, 1000)?;
                    true
                } else {
                    false
                }
            }
            "save" => {
                (has_folder || self.call("createFolder", &folder, 1000)?.bool())
                    && self
                        .call(
                            "writePassword",
                            &[
                                Arg::Int(handle),
                                Arg::Text("FNRDP"),
                                Arg::Text(key),
                                Arg::Text(request["password"].str()),
                                Arg::Text("FNRDP"),
                            ],
                            1000,
                        )?
                        .int()
                        == 0
            }
            "remove" => {
                !has_folder
                    || !self.call("hasEntry", &entry, 1000)?.bool()
                    || self.call("removeEntry", &entry, 1000)?.int() == 0
            }
            _ => false,
        };
        Ok(J::obj([
            ("success", success.into()),
            ("password", password),
        ]))
    }
}
/// A logind inhibitor is an owned, close-on-exec descriptor. Closing it (also
/// on a crash) releases sleep inhibition, independently of this D-Bus reply.
/// This does not inhibit screen locking or change any saved power settings.
/// Use the desktop-entry ID for `who` so desktop shells can resolve the
/// application's localized name and icon without guessing from a label.
pub(crate) fn inhibit_sleep(who: &str, why: &str) -> Option<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd;
    let result = (|| unsafe {
        dbus_threads_init_default();
        let connection = dbus_bus_get_private(1, std::ptr::null_mut());
        if connection.is_null() {
            return Err("System bus unavailable".to_owned());
        }
        dbus_connection_set_exit_on_disconnect(connection, 0);
        let mut bus = Bus {
            connection,
            handles: BTreeMap::new(),
        };
        let reply = bus.exchange(
            c"org.freedesktop.login1",
            c"/org/freedesktop/login1",
            c"org.freedesktop.login1.Manager",
            "Inhibit",
            &[
                Arg::Text("sleep"),
                Arg::Text(who),
                Arg::Text(why),
                Arg::Text("block"),
            ],
            1500,
        )?;
        let mut iter: DbusIter = std::mem::zeroed();
        if dbus_message_iter_init(reply.0, &mut iter) == 0
            || dbus_message_iter_get_arg_type(&mut iter) != 104
        {
            return Err("Sleep inhibitor returned no descriptor".into());
        }
        let mut fd = -1;
        // libdbus returns a new FD_CLOEXEC duplicate owned by the caller.
        dbus_message_iter_get_basic(&mut iter, (&mut fd as *mut i32).cast());
        if fd < 0 {
            return Err("Sleep inhibitor descriptor unavailable".into());
        }
        Ok(std::os::fd::OwnedFd::from_raw_fd(fd))
    })();
    match result {
        Ok(fd) => {
            eprintln!("{who}: automatic sleep inhibited during the remote session");
            Some(fd)
        }
        Err(error) => {
            eprintln!("{who}: could not inhibit sleep: {error}");
            None
        }
    }
}
/// Reuse the session-bus adapter; Klipper reads return latest text history.
/// Missing Klipper is a supported no-op; setters use KDE's system clipboard.
pub(crate) fn clipboard_text(set: Option<&str>) -> Option<String> {
    // Clipboard recovery must never wait for an interactive wallet unlock.
    static CLIPBOARD_BUS: OnceLock<Mutex<Option<Bus>>> = OnceLock::new();
    let mut guard = bus_for(&CLIPBOARD_BUS).ok()?;
    let bus = guard.as_mut()?;
    let args = set.map_or_else(Vec::new, |s| vec![Arg::Text(s)]);
    let reply = bus
        .call_service(
            c"org.kde.klipper",
            c"/klipper",
            c"org.kde.klipper.klipper",
            if set.is_some() {
                "setClipboardContents"
            } else {
                "getClipboardContents"
            },
            &args,
            100,
        )
        .ok()?;
    Some(reply.str().to_owned())
}
pub fn probe(wallet: &str, key: &str) -> J {
    bus()
        .map(|mut b| b.as_mut().unwrap().probe(wallet, key))
        .unwrap_or_else(|_| {
            J::obj([
                ("names", J::Array(vec![])),
                ("preferred", J::Null),
                ("found", false.into()),
            ])
        })
}
pub fn contains(wallet: &str, key: &str) -> bool {
    bus().is_ok_and(|mut b| b.as_mut().unwrap().contains(wallet, key))
}
pub fn perform(request: &J) -> J {
    bus()
        .and_then(|mut b| b.as_mut().unwrap().perform(request))
        .unwrap_or_else(|error| J::obj([("success", false.into()), ("error", error.into())]))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires logind sleep-inhibition permission; checks owned descriptor lifecycle"]
    fn live_sleep_inhibitors_release_independently() {
        use std::os::fd::AsRawFd;
        unsafe extern "C" {
            fn fcntl(fd: i32, command: i32, ...) -> i32;
        }
        let who = format!("FNRDP-TEST-{}", std::process::id());
        let count = || {
            let output = std::process::Command::new("systemd-inhibit")
                .args(["--list", "--no-pager"])
                .output()
                .unwrap();
            assert!(output.status.success());
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter(|line| line.contains(&who))
                .count()
        };
        assert_eq!(count(), 0);
        let one = inhibit_sleep(&who, "Scoped inhibitor test").unwrap();
        let two = inhibit_sleep(&who, "Independent inhibitor test").unwrap();
        assert_eq!(unsafe { fcntl(one.as_raw_fd(), 1) } & 1, 1);
        assert_eq!(count(), 2);
        drop(one);
        assert_eq!(count(), 1);
        drop(two);
        assert_eq!(count(), 0);
    }
    #[test]
    #[ignore = "Requires an authorized desktop with an unlocked system wallet"]
    fn live_wallet_roundtrip_removes_its_temporary_entry() {
        let probe = probe("", "");
        let wallet = probe["names"]
            .arr()
            .iter()
            .find(|v| v.str() == probe["preferred"].str())
            .or_else(|| probe["names"].arr().first())
            .expect("An existing wallet is required")
            .text();
        let key = format!(
            "FNRDP-test-{}",
            crate::crypto::hex(&crate::crypto::random::<16>().unwrap())
        );
        let request = |kind: &str| {
            J::obj([
                ("wallet", wallet.clone().into()),
                ("key", key.clone().into()),
                ("kind", kind.into()),
                ("password", "temporary round-trip fixture".into()),
                ("window", 0.into()),
            ])
        };
        let saved = perform(&request("save"));
        let found = contains(&wallet, &key);
        let loaded = perform(&request("load"));
        let removed = perform(&request("remove"));
        assert!(saved["success"].bool(), "{saved:?}");
        assert!(found);
        assert_eq!(loaded["password"].str(), "temporary round-trip fixture");
        assert!(removed["success"].bool());
        assert!(!contains(&wallet, &key));
    }
}
