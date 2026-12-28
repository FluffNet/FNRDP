//! Native Plasma transfer jobs over the existing session D-Bus service.
use crate::rdp::abi::DbusIter;
use std::{
    ffi::{CStr, CString, c_char, c_void},
    ptr,
    time::{Duration, Instant},
};
#[link(name = "dbus-1")]
unsafe extern "C" {
    fn dbus_threads_init_default() -> i32;
    fn dbus_bus_get_private(kind: i32, error: *mut c_void) -> *mut c_void;
    fn dbus_connection_set_exit_on_disconnect(bus: *mut c_void, enabled: i32);
    fn dbus_connection_close(bus: *mut c_void);
    fn dbus_connection_unref(bus: *mut c_void);
    fn dbus_message_new_method_call(
        destination: *const c_char,
        path: *const c_char,
        interface: *const c_char,
        method: *const c_char,
    ) -> *mut c_void;
    fn dbus_message_set_no_reply(message: *mut c_void, enabled: i32);
    fn dbus_message_unref(message: *mut c_void);
    fn dbus_message_get_type(message: *mut c_void) -> i32;
    fn dbus_message_get_path(message: *mut c_void) -> *const c_char;
    fn dbus_message_get_member(message: *mut c_void) -> *const c_char;
    fn dbus_message_iter_next(iter: *mut DbusIter) -> i32;
    fn dbus_message_iter_recurse(iter: *mut DbusIter, child: *mut DbusIter);
    fn dbus_message_iter_open_container(
        iter: *mut DbusIter,
        kind: i32,
        signature: *const c_char,
        child: *mut DbusIter,
    ) -> i32;
    fn dbus_message_iter_close_container(iter: *mut DbusIter, child: *mut DbusIter) -> i32;
    fn dbus_message_is_signal(
        message: *mut c_void,
        interface: *const c_char,
        member: *const c_char,
    ) -> i32;
    fn dbus_message_iter_init_append(message: *mut c_void, iter: *mut DbusIter);
    fn dbus_message_iter_append_basic(iter: *mut DbusIter, kind: i32, value: *const c_void) -> i32;
    fn dbus_message_iter_init(message: *mut c_void, iter: *mut DbusIter) -> i32;
    fn dbus_message_iter_get_arg_type(iter: *mut DbusIter) -> i32;
    fn dbus_message_iter_get_basic(iter: *mut DbusIter, value: *mut c_void);
    fn dbus_connection_send_with_reply_and_block(
        bus: *mut c_void,
        message: *mut c_void,
        timeout: i32,
        error: *mut c_void,
    ) -> *mut c_void;
    fn dbus_connection_send(bus: *mut c_void, message: *mut c_void, serial: *mut u32) -> i32;
    fn dbus_connection_flush(bus: *mut c_void);
    fn dbus_connection_read_write(bus: *mut c_void, timeout: i32) -> i32;
    fn dbus_connection_pop_message(bus: *mut c_void) -> *mut c_void;
    fn dbus_bus_add_match(bus: *mut c_void, rule: *const c_char, error: *mut c_void);
}

/// Destination applications still own their single native copy job. Observe
/// only job descriptions on this user's bus and relabel our exact virtual
/// source prefix; never inspect or alter other transfers or their contents.
pub struct SourceLabels {
    monitor: *mut c_void,
    bus: *mut c_void,
    prefix: String,
}
impl Drop for SourceLabels {
    fn drop(&mut self) {
        unsafe {
            for bus in [self.monitor, self.bus] {
                if !bus.is_null() {
                    dbus_connection_close(bus);
                    dbus_connection_unref(bus);
                }
            }
        }
    }
}
unsafe fn text(iter: &mut DbusIter) -> Option<String> {
    unsafe {
        if dbus_message_iter_get_arg_type(iter) != 115 {
            return None;
        }
        let mut pointer = ptr::null::<c_char>();
        dbus_message_iter_get_basic(iter, (&mut pointer as *mut *const c_char).cast());
        (!pointer.is_null()).then(|| CStr::from_ptr(pointer).to_string_lossy().into_owned())
    }
}
fn remote_source(value: &str, prefix: &str) -> bool {
    let value = value.strip_prefix("file://").unwrap_or(value);
    if value
        .strip_prefix(prefix)
        .is_some_and(|rest| rest.starts_with('/'))
    {
        return true;
    }
    // KIO shortens long source descriptions before publishing them. Accept a
    // middle-elided prefix only when both ends still identify this exact mount
    // and the complete remote generation component remains visible.
    let elided = value.split_once("...").or_else(|| value.split_once('…'));
    let Some((head, tail)) = elided else {
        return false;
    };
    let Some((suffix, rest)) = tail.split_once("/clipboard-") else {
        return false;
    };
    let Some((generation, _)) = rest.split_once('/') else {
        return false;
    };
    head.len() >= 32
        && suffix.ends_with("/view")
        && prefix.starts_with(head)
        && prefix.ends_with(suffix)
        && head.len() + suffix.len() < prefix.len()
        && !generation.is_empty()
        && generation.bytes().all(|c| c.is_ascii_digit())
}
impl SourceLabels {
    pub fn new(view: &std::path::Path) -> Result<Self, String> {
        unsafe {
            dbus_threads_init_default();
            let monitor = dbus_bus_get_private(0, ptr::null_mut());
            let bus = dbus_bus_get_private(0, ptr::null_mut());
            let labels = Self {
                monitor,
                bus,
                prefix: view.to_string_lossy().into_owned(),
            };
            if monitor.is_null() || bus.is_null() {
                return Err("Native copy source labeling is unavailable".into());
            }
            dbus_connection_set_exit_on_disconnect(monitor, 0);
            dbus_connection_set_exit_on_disconnect(bus, 0);
            let raw = dbus_message_new_method_call(
                c"org.freedesktop.DBus".as_ptr(),
                c"/org/freedesktop/DBus".as_ptr(),
                c"org.freedesktop.DBus.Monitoring".as_ptr(),
                c"BecomeMonitor".as_ptr(),
            );
            if raw.is_null() {
                return Err("Cannot create native copy observer".into());
            }
            let request = Message(raw);
            let mut iter = std::mem::zeroed();
            let mut array = std::mem::zeroed();
            dbus_message_iter_init_append(raw, &mut iter);
            if dbus_message_iter_open_container(&mut iter, 97, c"s".as_ptr(), &mut array) == 0 {
                return Err("Cannot create native copy filter".into());
            }
            for rule in [
                c"type='method_call',interface='org.kde.JobViewV2',member='setDescriptionField'",
                c"type='method_call',interface='org.kde.JobViewV3',member='update'",
            ] {
                let pointer = rule.as_ptr();
                if dbus_message_iter_append_basic(
                    &mut array,
                    115,
                    (&pointer as *const *const c_char).cast(),
                ) == 0
                {
                    return Err("Cannot add native copy filter".into());
                }
            }
            dbus_message_iter_close_container(&mut iter, &mut array);
            let flags = 0u32;
            dbus_message_iter_append_basic(&mut iter, 117, (&flags as *const u32).cast());
            let reply =
                dbus_connection_send_with_reply_and_block(monitor, request.0, 500, ptr::null_mut());
            if reply.is_null() {
                return Err("Native copy observer did not start".into());
            }
            let reply = Message(reply);
            if dbus_message_get_type(reply.0) == 3 {
                return Err("Session bus denied native copy source labeling".into());
            }
            Ok(labels)
        }
    }
    pub fn poll(&mut self) {
        unsafe {
            dbus_connection_read_write(self.monitor, 50);
            for _ in 0..100 {
                let raw = dbus_connection_pop_message(self.monitor);
                if raw.is_null() {
                    break;
                }
                let observed = Message(raw);
                if dbus_message_get_type(observed.0) != 1 {
                    continue;
                }
                let path = dbus_message_get_path(observed.0);
                let member = dbus_message_get_member(observed.0);
                if path.is_null() || member.is_null() {
                    continue;
                }
                let path = CStr::from_ptr(path).to_string_lossy();
                if !path.starts_with("/org/kde/notificationmanager/jobs/JobView_") {
                    continue;
                }
                let mut iter = std::mem::zeroed();
                if dbus_message_iter_init(observed.0, &mut iter) == 0 {
                    continue;
                }
                let mut fields = Vec::new();
                match CStr::from_ptr(member).to_bytes() {
                    b"setDescriptionField" if dbus_message_iter_get_arg_type(&mut iter) == 117 => {
                        let mut number = 0u32;
                        dbus_message_iter_get_basic(&mut iter, (&mut number as *mut u32).cast());
                        dbus_message_iter_next(&mut iter);
                        dbus_message_iter_next(&mut iter);
                        if let Some(value) = text(&mut iter) {
                            fields.push((number, value));
                        }
                    }
                    b"update" if dbus_message_iter_get_arg_type(&mut iter) == 97 => {
                        let mut array = std::mem::zeroed();
                        dbus_message_iter_recurse(&mut iter, &mut array);
                        while dbus_message_iter_get_arg_type(&mut array) == 101 {
                            let mut entry = std::mem::zeroed();
                            dbus_message_iter_recurse(&mut array, &mut entry);
                            let key = text(&mut entry).unwrap_or_default();
                            if let Some(number) = ["descriptionValue1", "descriptionValue2"]
                                .iter()
                                .position(|k| *k == key)
                            {
                                dbus_message_iter_next(&mut entry);
                                if dbus_message_iter_get_arg_type(&mut entry) == 118 {
                                    let mut value = std::mem::zeroed();
                                    dbus_message_iter_recurse(&mut entry, &mut value);
                                    if let Some(value) = text(&mut value) {
                                        fields.push((number as u32, value));
                                    }
                                }
                            }
                            if dbus_message_iter_next(&mut array) == 0 {
                                break;
                            }
                        }
                    }
                    _ => {}
                }
                for (number, value) in fields {
                    if number <= 1 && remote_source(&value, &self.prefix) {
                        if let Some(update) = message(
                            &path,
                            c"org.kde.JobViewV2",
                            "setDescriptionField",
                            &[
                                Arg::UInt(number),
                                Arg::Text("Source"),
                                Arg::Text("Remote Desktop"),
                            ],
                        ) {
                            dbus_message_set_no_reply(update.0, 1);
                            dbus_connection_send(self.bus, update.0, ptr::null_mut());
                        }
                    }
                }
            }
            dbus_connection_flush(self.bus);
        }
    }
}
struct Message(*mut c_void);
impl Drop for Message {
    fn drop(&mut self) {
        unsafe { dbus_message_unref(self.0) };
    }
}
enum Arg<'a> {
    Text(&'a str),
    Int(i32),
    UInt(u32),
    Amount(u64),
}
unsafe fn message(path: &str, interface: &CStr, method: &str, args: &[Arg<'_>]) -> Option<Message> {
    unsafe {
        let path = CString::new(path).ok()?;
        let method = CString::new(method).ok()?;
        let raw = dbus_message_new_method_call(
            c"org.kde.JobViewServer".as_ptr(),
            path.as_ptr(),
            interface.as_ptr(),
            method.as_ptr(),
        );
        if raw.is_null() {
            return None;
        }
        let message = Message(raw);
        let mut iter = std::mem::zeroed();
        dbus_message_iter_init_append(raw, &mut iter);
        for arg in args {
            let ok = match arg {
                Arg::Text(text) => {
                    let text = CString::new(*text).ok()?;
                    let pointer = text.as_ptr();
                    dbus_message_iter_append_basic(
                        &mut iter,
                        115,
                        (&pointer as *const *const c_char).cast(),
                    )
                }
                Arg::Int(value) => {
                    dbus_message_iter_append_basic(&mut iter, 105, (value as *const i32).cast())
                }
                Arg::UInt(value) => {
                    dbus_message_iter_append_basic(&mut iter, 117, (value as *const u32).cast())
                }
                Arg::Amount(value) => {
                    dbus_message_iter_append_basic(&mut iter, 116, (value as *const u64).cast())
                }
            };
            if ok == 0 {
                return None;
            }
        }
        Some(message)
    }
}
pub struct Job {
    bus: *mut c_void,
    path: String,
    started: Instant,
    updated: Instant,
    ended: bool,
}
impl Job {
    pub fn new() -> Option<Self> {
        unsafe {
            dbus_threads_init_default();
            let bus = dbus_bus_get_private(0, ptr::null_mut());
            if bus.is_null() {
                return None;
            }
            dbus_connection_set_exit_on_disconnect(bus, 0);
            let mut job = Self {
                bus,
                path: String::new(),
                started: Instant::now(),
                updated: Instant::now() - Duration::from_secs(1),
                ended: false,
            };
            let request = message(
                "/JobViewServer",
                c"org.kde.JobViewServer",
                "requestView",
                &[Arg::Text("FNRDP"), Arg::Text("com.flufflinux.FNRDP"), Arg::Int(1)],
            )?;
            let raw =
                dbus_connection_send_with_reply_and_block(bus, request.0, 500, ptr::null_mut());
            if raw.is_null() {
                return None;
            }
            let reply = Message(raw);
            let mut iter = std::mem::zeroed();
            if dbus_message_get_type(reply.0) == 3
                || dbus_message_iter_init(reply.0, &mut iter) == 0
                || dbus_message_iter_get_arg_type(&mut iter) != 111
            {
                return None;
            }
            let mut path = ptr::null::<c_char>();
            dbus_message_iter_get_basic(&mut iter, (&mut path as *mut *const c_char).cast());
            if path.is_null() {
                return None;
            }
            job.path = CStr::from_ptr(path).to_str().ok()?.to_owned();
            let rule = CString::new(format!(
                "type='signal',path='{}',interface='org.kde.JobViewV2',member='cancelRequested'",
                job.path
            ))
            .ok()?;
            dbus_bus_add_match(bus, rule.as_ptr(), ptr::null_mut());
            job.call(
                "setInfoMessage",
                &[Arg::Text("Receiving files from Remote Desktop")],
            );
            Some(job)
        }
    }
    fn call(&mut self, method: &str, args: &[Arg<'_>]) {
        unsafe {
            if self.path.is_empty() {
                return;
            }
            if let Some(message) = message(&self.path, c"org.kde.JobViewV2", method, args) {
                dbus_message_set_no_reply(message.0, 1);
                dbus_connection_send(self.bus, message.0, ptr::null_mut());
            }
        }
    }
    pub fn update(&mut self, progress: &super::files::Progress) {
        if self.updated.elapsed() < Duration::from_millis(200) {
            return;
        }
        self.updated = Instant::now();
        self.call(
            "setTotalAmount",
            &[Arg::Amount(progress.total), Arg::Text("bytes")],
        );
        self.call(
            "setProcessedAmount",
            &[Arg::Amount(progress.received), Arg::Text("bytes")],
        );
        self.call(
            "setTotalAmount",
            &[Arg::Amount(progress.files), Arg::Text("files")],
        );
        self.call(
            "setProcessedAmount",
            &[Arg::Amount(progress.finished), Arg::Text("files")],
        );
        self.call(
            "setPercent",
            &[Arg::UInt(if progress.total == 0 {
                0
            } else {
                ((progress.received as u128 * 100) / progress.total as u128).min(100) as u32
            })],
        );
        let speed =
            (progress.received as f64 / self.started.elapsed().as_secs_f64().max(0.001)) as u64;
        self.call("setSpeed", &[Arg::Amount(speed)]);
        if !progress.name.is_empty() {
            self.call(
                "setDescriptionField",
                &[Arg::UInt(0), Arg::Text("File"), Arg::Text(&progress.name)],
            );
        }
        unsafe { dbus_connection_flush(self.bus) };
    }
    pub fn complete(&mut self, progress: &super::files::Progress) {
        self.updated = Instant::now() - Duration::from_secs(1);
        self.update(progress);
    }
    pub fn cancelled(&mut self) -> bool {
        unsafe {
            dbus_connection_read_write(self.bus, 0);
            let mut cancelled = false;
            loop {
                let raw = dbus_connection_pop_message(self.bus);
                if raw.is_null() {
                    break;
                }
                let message = Message(raw);
                let path = dbus_message_get_path(message.0);
                if !path.is_null()
                    && CStr::from_ptr(path).to_bytes() == self.path.as_bytes()
                    && dbus_message_is_signal(
                        message.0,
                        c"org.kde.JobViewV2".as_ptr(),
                        c"cancelRequested".as_ptr(),
                    ) != 0
                {
                    cancelled = true;
                }
            }
            cancelled
        }
    }
    pub fn finish(&mut self, error: &str) {
        if self.ended {
            return;
        }
        self.ended = true;
        if error.is_empty() {
            self.call("setPercent", &[Arg::UInt(100)]);
        }
        self.call("terminate", &[Arg::Text(error)]);
        unsafe { dbus_connection_flush(self.bus) };
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.finish("File transfer cancelled before completion");
        unsafe {
            dbus_connection_close(self.bus);
            dbus_connection_unref(self.bus);
        }
    }
}

#[cfg(test)]
mod source_tests {
    use super::*;
    #[test]
    fn source_label_matches_only_this_sessions_virtual_files() {
        let prefix = "/run/fnrdp-host-sy/clipboard-session-123-deadbeef/view";
        assert!(remote_source(&format!("{prefix}/clipboard-1/a.7z"), prefix));
        assert!(remote_source(
            &format!("file://{prefix}/clipboard-1/a.7z"),
            prefix
        ));
        let actual = "/run/fnrdp-host-sy/clipboard-session-694220-cf8aa63bab1d75c9/view";
        assert!(remote_source(
            "/run/fnrdp-host-sy/clipboard-session-694220-cf8a...d75c9/view/clipboard-1792828378036147397/huge.7z",
            actual
        ));
        assert!(!remote_source(
            "/run/fnrdp-host-sy/clipboard-session-123-abcd...d75c9/view/clipboard-123/huge.7z",
            actual
        ));
        for source in [
            "Remote Desktop",
            "/home/sy/Documents/a.7z",
            "/run/fnrdp-host-mai/clipboard-session-123-deadbeef/view/clipboard-1/a.7z",
            "/run/fnrdp-host-sy/clipboard-session-123-deadbeef/view-other/a.7z",
        ] {
            assert!(!remote_source(source, prefix));
        }
    }
}
