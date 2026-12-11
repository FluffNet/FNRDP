//! KDE's native Network locations, scoped to the redirected-folder mount.
//! The native KDE Places API owns sidebar persistence and notifications.
use std::{
    ffi::{CString, c_char, c_int, c_void},
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn sidebar(operation: &str, link: &Path, label: Option<&str>) -> Result<(), String> {
    let name = link
        .file_stem()
        .and_then(|n| n.to_str())
        .ok_or("Invalid folder location")?;
    let app = std::env::var_os("FNRDP_PLACES_APP").unwrap_or_else(|| "/usr/bin/fnrdp".into());
    let mut command = Command::new(app);
    command.args(["--folder-places", operation, &format!("remote:/{name}")]);
    if let Some(label) = label {
        command.arg(label);
    }
    let mut child = command
        .env("QT_QPA_PLATFORM", "offscreen")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() {
                    Ok(())
                } else {
                    Err("KDE Places update failed".into())
                };
            }
            Ok(None) if started.elapsed() < Duration::from_secs(5) => {
                std::thread::sleep(Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("KDE Places update timed out".into());
            }
        }
    }
}

pub(super) struct Location {
    link: PathBuf,
    target: PathBuf,
    notify: bool,
}

unsafe extern "C" {
    fn dbus_threads_init_default() -> c_int;
    fn dbus_bus_get_private(kind: c_int, error: *mut c_void) -> *mut c_void;
    fn dbus_message_new_signal(
        path: *const c_char,
        interface: *const c_char,
        name: *const c_char,
    ) -> *mut c_void;
    fn dbus_message_append_args(message: *mut c_void, first: c_int, ...) -> c_int;
    fn dbus_connection_send(
        connection: *mut c_void,
        message: *mut c_void,
        serial: *mut u32,
    ) -> c_int;
    fn dbus_connection_flush(connection: *mut c_void);
    fn dbus_connection_set_exit_on_disconnect(connection: *mut c_void, exit: c_int);
    fn dbus_connection_close(connection: *mut c_void);
    fn dbus_connection_unref(connection: *mut c_void);
    fn dbus_message_unref(message: *mut c_void);
}

fn notify(link: &Path, added: bool) {
    // The existing KDirNotify interface refreshes already-open Dolphin views.
    // Missing KDE/session-bus support must never break the actual filesystem.
    let Some(name) = link.file_stem().and_then(|n| n.to_str()) else {
        return;
    };
    let Ok(url) = CString::new(if added {
        "remote:/".into()
    } else {
        format!("remote:/{name}")
    }) else {
        return;
    };
    unsafe {
        dbus_threads_init_default();
        let bus = dbus_bus_get_private(0, std::ptr::null_mut());
        if bus.is_null() {
            return;
        }
        dbus_connection_set_exit_on_disconnect(bus, 0);
        let message = dbus_message_new_signal(
            c"/".as_ptr(),
            c"org.kde.KDirNotify".as_ptr(),
            if added {
                c"FilesAdded".as_ptr()
            } else {
                c"FilesRemoved".as_ptr()
            },
        );
        if !message.is_null() {
            let text = url.as_ptr();
            let strings = [text];
            let array = strings.as_ptr();
            let appended = if added {
                dbus_message_append_args(message, 115, &text, 0)
            } else {
                dbus_message_append_args(message, 97, 115, &array, 1i32, 0)
            };
            if appended != 0 {
                dbus_connection_send(bus, message, std::ptr::null_mut());
                dbus_connection_flush(bus);
            }
            dbus_message_unref(message);
        }
        dbus_connection_close(bus);
        dbus_connection_unref(bus);
    }
}

fn data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
}

impl Location {
    pub(super) fn show(folder: &Path, name: &str) -> Result<Self, String> {
        // systemd removes this private directory on any helper exit, including
        // SIGKILL. Dolphin skips the resulting unreadable link after a crash.
        let runtime = std::env::var_os("RUNTIME_DIRECTORY")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or("Missing folder-service runtime directory")?;
        let label = if name.starts_with("FNRDP - ") || name == "FNRDP Shared Folder" {
            name.to_owned()
        } else {
            format!("FNRDP - {name}")
        };
        let mut location = Self::create_named(
            &data_home().ok_or("Missing user data directory")?,
            &runtime,
            &folder.join(name),
            &label,
        )?;
        location.notify = true;
        notify(&location.link, true);
        if let Err(error) = sidebar("add", &location.link, Some(&label)) {
            eprintln!("Cannot add client folders to Dolphin's sidebar: {error}");
        }
        Ok(location)
    }

    #[cfg(test)]
    fn create(data: &Path, runtime: &Path, folder: &Path) -> Result<Self, String> {
        Self::create_named(data, runtime, folder, "FNRDP Shared Folder")
    }
    fn create_named(
        data: &Path,
        runtime: &Path,
        folder: &Path,
        label: &str,
    ) -> Result<Self, String> {
        if label.is_empty()
            || label.len() > 768
            || label.chars().any(|c| c.is_control() || c == '\\')
        {
            return Err("Invalid shared-folder label".into());
        }
        let remote = data.join("remoteview");
        fs::create_dir_all(&remote).map_err(|e| e.to_string())?;
        let token = crate::crypto::hex(&crate::crypto::random::<16>()?);
        let name = format!("fnrdp-client-folders-{token}.desktop");
        let target = runtime.join(&name);
        let content = format!(
            "[Desktop Entry]\nType=Link\nName={label}\nName[he]={label}\nIcon=folder-remote\nURL={}\n",
            crate::launch::file_url(folder)
        );
        crate::storage::atomic_write(&target, content.as_bytes(), true)?;
        let link = remote.join(name);
        if let Err(error) = symlink(&target, &link) {
            let _ = fs::remove_file(&target);
            return Err(error.to_string());
        }
        Ok(Self {
            link,
            target,
            notify: false,
        })
    }
}

impl Drop for Location {
    fn drop(&mut self) {
        // Preserve anything the user replaced while connected.
        if fs::read_link(&self.link).ok().as_ref() == Some(&self.target) {
            let _ = fs::remove_file(&self.link);
            if self.notify {
                if let Err(error) = sidebar("remove", &self.link, None) {
                    eprintln!("Cannot remove client folders from Dolphin's sidebar: {error}");
                }
                notify(&self.link, false);
            }
        }
        let _ = fs::remove_file(&self.target);
    }
}

/// Called by the unit's stop hook too, including after a crashed mount helper.
pub(super) fn cleanup() {
    let Some(data) = data_home() else { return };
    let Some(runtime) = std::env::var_os("RUNTIME_DIRECTORY").map(PathBuf::from) else {
        return;
    };
    let Ok(entries) = fs::read_dir(data.join("remoteview")) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let link = entry.path();
        let Some(name) = link.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("fnrdp-client-folders-") || !name.ends_with(".desktop") {
            continue;
        }
        if fs::read_link(&link).ok().as_deref() == Some(runtime.join(name).as_path()) {
            if let Err(error) = sidebar("remove", &link, None) {
                eprintln!("Cannot clean up client folders in Dolphin's sidebar: {error}");
            }
            let _ = fs::remove_file(&link);
            notify(&link, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_location_is_session_scoped_and_preserves_other_locations() {
        let root = std::env::temp_dir().join(format!(
            "fnrdp-location-{}-{}",
            std::process::id(),
            crate::crypto::hex(&crate::crypto::random::<8>().unwrap())
        ));
        fs::create_dir_all(&root).unwrap();
        let other = root.join("remoteview/other.desktop");
        fs::create_dir_all(other.parent().unwrap()).unwrap();
        fs::write(&other, "unrelated user location").unwrap();
        let folder = Path::new("/run/fnrdp-host-test/Client devices # תיקיות");
        let location = Location::create(&root, &root.join("runtime"), folder).unwrap();
        let link = location.link.clone();
        let content = fs::read_to_string(&link).unwrap();
        assert!(content.contains("Name=FNRDP Shared Folder\n"));
        assert!(content.contains(&format!("URL={}\n", crate::launch::file_url(folder))));
        let second = Location::create(&root, &root.join("second-runtime"), folder).unwrap();
        assert_ne!(second.link, link);
        drop(location);
        assert!(fs::symlink_metadata(&link).is_err());
        assert!(second.link.exists());
        // systemd's RuntimeDirectory removal on an abnormal service exit.
        fs::remove_dir_all(root.join("second-runtime")).unwrap();
        assert!(
            !second.link.exists(),
            "A crashed session must not advertise a readable location"
        );
        assert_eq!(
            fs::read_to_string(other).unwrap(),
            "unrelated user location"
        );
        drop(second);
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    use crate::{
        host::devices::{entry, receive, send},
        json::J,
    };
    use std::{
        io::ErrorKind,
        os::unix::net::{UnixListener, UnixStream},
        process::Command,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
        thread,
        time::{Duration, Instant},
    };

    fn wait_for(mut predicate: impl FnMut() -> bool) {
        let started = Instant::now();
        while !predicate() {
            assert!(
                started.elapsed() < Duration::from_secs(12),
                "Folder lifecycle timed out"
            );
            thread::sleep(Duration::from_millis(100));
        }
    }

    fn kio(data: &Path, operation: &str, url: &str) -> String {
        let output = Command::new("dbus-run-session")
            .args([
                "--",
                "kioclient",
                "--platform",
                "offscreen",
                "--noninteractive",
                operation,
                url,
            ])
            .env("XDG_DATA_HOME", data)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "KIO failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn in_sidebar(data: &Path, url: &str) -> bool {
        let app = std::env::var_os("FNRDP_PLACES_APP").expect("Set the built fnrdp path");
        Command::new(app)
            .args(["--folder-places", "check", url])
            .env("QT_QPA_PLATFORM", "offscreen")
            .env("XDG_DATA_HOME", data)
            .env("XDG_CONFIG_HOME", data.join("config"))
            .env("XDG_CACHE_HOME", data.join("cache"))
            .output()
            .unwrap()
            .status
            .success()
    }

    #[test]
    #[ignore = "Requires user systemd, FUSE, KIO and FNRDP_FOLDER_TEST_HOST; uses private fixtures"]
    fn real_mount_dolphin_network_hotplug_disconnect_and_crash() {
        let host = std::env::var("FNRDP_FOLDER_TEST_HOST").expect("Set the built fnrdp-host path");
        let places_app = std::env::var("FNRDP_PLACES_APP").expect("Set the built fnrdp path");
        let token = crate::crypto::hex(&crate::crypto::random::<8>().unwrap());
        let base = std::env::temp_dir().join(format!("fnrdp-folder-live-{token}"));
        let data = base.join("data");
        fs::create_dir_all(&base).unwrap();
        for crash in [false, true] {
            let root = base.join(if crash { "crash" } else { "disconnect" });
            fs::create_dir(&root).unwrap();
            let socket = root.join("devices.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            listener.set_nonblocking(true).unwrap();
            let shared = Arc::new(AtomicBool::new(false));
            let stop = Arc::new(AtomicBool::new(false));
            let connection = Arc::new(Mutex::new(None::<UnixStream>));
            let (advertised, ending, peer) = (shared.clone(), stop.clone(), connection.clone());
            let server = thread::spawn(move || {
                let mut socket = loop {
                    if ending.load(Ordering::Acquire) {
                        return;
                    }
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(20))
                        }
                        Err(e) => panic!("{e}"),
                    }
                };
                *peer.lock().unwrap() = Some(socket.try_clone().unwrap());
                while let Ok(request) = receive(&mut socket) {
                    let value = match request["op"].str() {
                        "ping" => advertised.load(Ordering::Acquire).into(),
                        "list" if request["path"].str() == "/" => {
                            J::Array(if advertised.load(Ordering::Acquire) {
                                vec![entry("Shared", 0, true, 0)]
                            } else {
                                vec![]
                            })
                        }
                        "list" => J::Array(vec![entry("probe.txt", 13, false, 0)]),
                        "stat" => entry("probe.txt", 13, false, 0),
                        "open" => J::obj([("device", 1.into()), ("file", 1.into())]),
                        "read" => {
                            let text = b"folder works\n";
                            let offset = request["offset"].int().max(0) as usize;
                            let count = request["length"].int().max(0) as usize;
                            crate::host::devices::hex(
                                text.get(offset..offset.saturating_add(count).min(text.len()))
                                    .unwrap_or_default(),
                            )
                            .into()
                        }
                        _ => J::Null,
                    };
                    if send(
                        &mut socket,
                        &J::obj([("error", 0.into()), ("value", value)]),
                    )
                    .is_err()
                    {
                        break;
                    }
                }
            });
            let unit = format!("fnrdp-folder-live-{token}-{}.service", u8::from(crash));
            struct Service(String);
            impl Drop for Service {
                fn drop(&mut self) {
                    let _ = Command::new("systemctl")
                        .args(["--user", "stop", &self.0])
                        .output();
                }
            }
            let _service = Service(unit.clone());
            let output = Command::new("systemd-run")
                .args(["--user", "--quiet", "--collect"])
                .arg(format!("--unit={unit}"))
                .arg(format!(
                    "--property=RuntimeDirectory=fnrdp-folder-live-{token}-{}",
                    u8::from(crash)
                ))
                .arg("--property=RuntimeDirectoryMode=0700")
                .arg(format!("--property=ExecStopPost={host} --unmount-drives"))
                .arg(format!("--setenv=FNRDP_HOST_RUNTIME={}", root.display()))
                .arg(format!("--setenv=XDG_DATA_HOME={}", data.display()))
                .arg(format!(
                    "--setenv=XDG_CONFIG_HOME={}",
                    data.join("config").display()
                ))
                .arg(format!(
                    "--setenv=XDG_CACHE_HOME={}",
                    data.join("cache").display()
                ))
                .arg(format!("--setenv=FNRDP_PLACES_APP={places_app}"))
                .args([&host, "--mount-drives", socket.to_str().unwrap()])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            wait_for(|| connection.lock().unwrap().is_some());
            let mount = root.join("Client devices");
            let mounted = || {
                fs::read_to_string("/proc/self/mountinfo")
                    .unwrap()
                    .contains(&mount.to_string_lossy().replace(' ', "\\040"))
            };
            wait_for(mounted);
            assert!(!kio(&data, "ls", "remote:/").contains("FNRDP - Shared"));
            shared.store(true, Ordering::Release);
            let location = || {
                fs::read_dir(data.join("remoteview"))
                    .ok()
                    .into_iter()
                    .flatten()
                    .filter_map(Result::ok)
                    .find(|e| e.path().exists())
            };
            wait_for(|| location().is_some());
            let link = location().unwrap().path();
            let url = format!("remote:/{}", link.file_stem().unwrap().to_str().unwrap());
            wait_for(|| in_sidebar(&data, &url));
            assert!(
                fs::read_to_string(&link)
                    .unwrap()
                    .contains("Name=FNRDP - Shared\n")
            );
            assert!(kio(&data, "ls", "remote:/").contains("FNRDP - Shared"));
            assert!(kio(&data, "ls", &url).contains("probe.txt"));
            assert_eq!(
                fs::read_to_string(mount.join("Shared/probe.txt")).unwrap(),
                "folder works\n"
            );
            assert_eq!(
                kio(
                    &data,
                    "cat",
                    &crate::launch::file_url(&mount.join("Shared/probe.txt"))
                ),
                "folder works\n"
            );
            shared.store(false, Ordering::Release);
            wait_for(|| !link.exists());
            wait_for(|| !in_sidebar(&data, &url));
            shared.store(true, Ordering::Release);
            wait_for(|| location().is_some());
            let link = location().unwrap().path();
            let url = format!("remote:/{}", link.file_stem().unwrap().to_str().unwrap());
            wait_for(|| in_sidebar(&data, &url));
            if crash {
                assert!(
                    Command::new("systemctl")
                        .args(["--user", "kill", "--kill-whom=main", "--signal=KILL", &unit])
                        .status()
                        .unwrap()
                        .success()
                );
            } else {
                connection
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .shutdown(std::net::Shutdown::Both)
                    .unwrap();
            }
            wait_for(|| !mounted());
            wait_for(|| !link.exists());
            wait_for(|| !in_sidebar(&data, &url));
            assert!(!kio(&data, "ls", "remote:/").contains("FNRDP - Shared"));
            stop.store(true, Ordering::Release);
            server.join().unwrap();
            eprintln!(
                "Verified {}: real FUSE unmounted and KDE Network location removed",
                if crash { "SIGKILL" } else { "connection loss" }
            );
        }
        fs::remove_dir_all(base).unwrap();
    }
}
