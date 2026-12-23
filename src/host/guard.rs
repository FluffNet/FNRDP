//! Per-account PAM broker. This process never accepts TCP or reads input devices.
//! The shared seat broker serializes locked desktop startup across accounts.
use super::{auth, reconnect};
use std::{
    fs,
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    },
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
#[repr(C)]
struct Credentials {
    pid: i32,
    uid: u32,
    gid: u32,
}
unsafe extern "C" {
    fn geteuid() -> u32;
    fn chown(path: *const std::ffi::c_char, uid: u32, gid: u32) -> i32;
    fn getsockopt(
        fd: i32,
        level: i32,
        option: i32,
        value: *mut std::ffi::c_void,
        len: *mut u32,
    ) -> i32;
}
struct Seat {
    lease: Option<UnixStream>,
}
impl Seat {
    fn protect(&mut self) -> Result<(), String> {
        if self.lease.is_none() {
            self.lease = Some(super::seat::hold()?);
        }
        Ok(())
    }
    fn release(&mut self) {
        self.lease.take();
    }
}
fn uid(user: &str, group: bool) -> Result<u32, String> {
    let out = Command::new("/usr/bin/id")
        .args([if group { "-g" } else { "-u" }, user])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("Unknown desktop account".into());
    }
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .map_err(|_| "Invalid desktop account ID".into())
}
pub(super) fn checked_sessions(user_uid: u32) -> Result<Vec<String>, String> {
    let out = Command::new("/usr/bin/loginctl")
        .args(["list-sessions", "--no-legend", "--no-pager"])
        .output().map_err(|e| format!("Cannot enumerate login sessions: {e}"))?;
    if !out.status.success() {
        return Err(format!("Cannot enumerate login sessions: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let fields = line.split_whitespace().collect::<Vec<_>>();
            if fields.len() >= 4
                && fields[1].parse::<u32>().ok() == Some(user_uid)
                && fields[3].starts_with("seat")
            {
                Some(fields[0].to_owned())
            } else {
                None
            }
        })
        .collect())
}
pub(super) fn sessions(user_uid: u32) -> Vec<String> {
    checked_sessions(user_uid).unwrap_or_default()
}
pub(super) fn session_command(operation: &str, user_uid: u32) {
    for id in sessions(user_uid) {
        let _ = Command::new("/usr/bin/loginctl")
            .args([operation, "--no-ask-password", &id])
            .status();
    }
}
pub struct Login {
    stream: UnixStream,
    prepared: bool,
}
impl Login {
    fn request(&mut self, operation: u8) -> Result<(), String> {
        self.stream.write_all(&[operation]).map_err(|e| e.to_string())?;
        let mut reply = [0];
        self.stream.read_exact(&mut reply).map_err(|e| e.to_string())?;
        if reply == [1] {
            Ok(())
        } else {
            Err("The local desktop login helper could not complete the request".into())
        }
    }
    pub fn prepare(&mut self) -> Result<(), String> {
        self.request(b'P')?;
        self.prepared = true;
        Ok(())
    }
    pub fn ready(&mut self) -> Result<(), String> {
        self.request(b'R')
    }
    pub fn physical_cameras(&mut self) -> Result<(), String> { self.request(b'V') }
    pub fn physical_playback(&mut self) -> Result<(), String> {
        self.request(b'A')
    }
    pub fn disconnected(&mut self, recover: bool) {
        // Authentication can succeed while a previous connection is still
        // closing. That pending login has no desktop to lock or detach.
        if self.prepared {
            let _ = self.request(if recover { b'D' } else { b'L' });
        }
    }
    pub fn cookie(&mut self) -> Result<reconnect::Cookie, String> {
        self.request(b'C')?;
        let mut bytes = crate::crypto::Secret(vec![0; 20]);
        self.stream.read_exact(&mut bytes.0).map_err(|e| e.to_string())?;
        Ok(reconnect::Cookie {
            id: u32::from_le_bytes(bytes.0[..4].try_into().unwrap()),
            random: bytes.0[4..].try_into().unwrap(),
        })
    }
}
pub fn verify(user: &str, password: &str) -> Option<Login> {
    if password.len() > 4096 || password.is_empty() {
        return None;
    }
    let path = format!("/run/fnrdp-host-auth-{user}/auth.sock");
    let Ok(mut socket) = UnixStream::connect(path) else {
        eprintln!("The local account authentication service is unavailable");
        return None;
    };
    let _ = socket.set_read_timeout(Some(Duration::from_secs(50)));
    let _ = socket.set_write_timeout(Some(Duration::from_secs(3)));
    if socket
        .write_all(&(password.len() as u32).to_le_bytes())
        .is_err()
        || socket.write_all(password.as_bytes()).is_err()
    {
        return None;
    }
    let mut reply = [0u8; 1];
    (socket.read_exact(&mut reply).is_ok() && reply == [1]).then_some(Login { stream: socket, prepared: false })
}
pub fn resume(user: &str, request: &reconnect::Request) -> Option<Login> {
    let mut socket = UnixStream::connect(format!("/run/fnrdp-host-auth-{user}/auth.sock")).ok()?;
    socket
        .set_read_timeout(Some(Duration::from_secs(50)))
        .ok()?;
    socket
        .set_write_timeout(Some(Duration::from_secs(3)))
        .ok()?;
    socket.write_all(&u32::MAX.to_le_bytes()).ok()?;
    let mut wire = request.encode();
    let sent = socket.write_all(&wire);
    crate::crypto::erase(&mut wire);
    sent.ok()?;
    let mut reply = [0];
    (socket.read_exact(&mut reply).is_ok() && reply == [1]).then_some(Login { stream: socket, prepared: false })
}
fn authenticate(
    mut stream: UnixStream,
    user: &str,
    user_uid: u32,
    tickets: &Mutex<reconnect::Tickets>,
    wallet_epoch: &Arc<Mutex<u64>>,
    audio_access: &Arc<Mutex<super::audio::physical::AccessState>>,
    camera_access: &Arc<Mutex<super::camera::access::AccessState>>,
    storage_access: &Arc<Mutex<super::storage::Access>>,
) -> bool {
    let mut credentials = Credentials {
        pid: 0,
        uid: u32::MAX,
        gid: u32::MAX,
    };
    let mut length = std::mem::size_of::<Credentials>() as u32;
    if unsafe {
        getsockopt(
            stream.as_raw_fd(),
            1,
            17,
            (&mut credentials as *mut Credentials).cast(),
            &mut length,
        )
    } != 0
        || credentials.uid != user_uid
    {
        return false;
    }
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let mut length = [0u8; 4];
    if stream.read_exact(&mut length).is_err() {
        return false;
    }
    let n = u32::from_le_bytes(length);
    let policy = reconnect::Policy::read(user).ok();
    let mut wallet_login = None;
    let mut resumed_epoch = None;
    let accepted = if n == u32::MAX {
        let mut wire = [0; 28];
        if stream.read_exact(&mut wire).is_err() {
            return false;
        }
        let request = reconnect::Request::decode(&wire);
        crate::crypto::erase(&mut wire);
        request.is_some_and(|request| {
            if !auth::account_allowed(user) {
                return false;
            }
            let started = Instant::now();
            loop {
                let Ok(epoch) = reconnect::Epoch::read(user, user_uid) else {
                    return false;
                };
                if Some(&epoch.policy) != policy.as_ref() {
                    return false;
                }
                {
                    let mut wallet = wallet_epoch.lock().unwrap();
                    let mut tickets = tickets.lock().unwrap();
                    let now = Instant::now();
                    if tickets.consume(&request, &epoch, now) {
                        *wallet = wallet.wrapping_add(1);
                        resumed_epoch = Some(*wallet);
                        return true;
                    }
                    if !tickets.waiting_for_detach(&request, &epoch, now)
                        || started.elapsed() >= Duration::from_secs(3)
                    {
                        return false;
                    }
                }
                // A valid ARC proof can arrive before the old socket finishes
                // locking its desktop. Never wait with either state lock held.
                thread::sleep(Duration::from_millis(30));
            }
        })
    } else {
        if !(1..=4096).contains(&n) {
            return false;
        }
        let mut bytes = crate::crypto::Secret(vec![0; n as usize]);
        if stream.read_exact(&mut bytes.0).is_err() {
            return false;
        }
        let accepted = std::str::from_utf8(&bytes.0).ok().is_some_and(|password| {
            let accepted = auth::check(user, password);
            if accepted {
                wallet_login = Some(super::wallet_login::Login::new(password));
            }
            accepted
        });
        if accepted {
            tickets.lock().unwrap().clear();
        }
        accepted
    } && policy.is_some()
        && reconnect::Policy::read(user).ok() == policy;
    if n == u32::MAX {
        eprintln!(
            "TLS reconnect proof {}",
            if accepted { "accepted" } else { "rejected" }
        );
    }
    if stream.write_all(&[u8::from(accepted)]).is_err() || !accepted {
        cancel_pending_wallet_resume(wallet_epoch, resumed_epoch, user_uid);
        return false;
    }
    // Retain this authenticated local socket, rather than accepting privileged
    // follow-up requests based only on a caller's UID. Erase a pending wallet
    // password if the authenticated caller never prepares its desktop.
    let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
    // Each authenticated control socket owns its own physical-input lease.
    // A pending or closing replacement must never release another login's.
    let mut seat = Seat { lease: None };
    let mut prepared = false;
    let mut login_screen = None;
    let mut ready = false;
    let mut remote_login = None;
    let mut switch_watch = None;
    let mut sleep_inhibitor = None;
    let mut locked = false;
    let mut operation = [0];
    let mut physical_audio = None;
    let mut physical_cameras = None;
    let mut storage = None;
    while stream.read_exact(&mut operation).is_ok() {
        if operation[0] == b'V' && ready {
            let result = if physical_cameras.is_none() {
                super::camera::access::Lease::acquire(camera_access.clone(), user, user_uid)
                    .map(|lease| physical_cameras = Some(lease))
            } else { Ok(()) };
            if let Err(error) = &result { eprintln!("Native camera access: {error}"); }
            if stream.write_all(&[u8::from(result.is_ok())]).is_err() { break; }
            continue;
        }
        if operation[0] == b'A' && ready {
            let result = if physical_audio.is_none() {
                super::audio::physical::Lease::acquire(audio_access.clone(), user, user_uid)
                    .map(|lease| physical_audio = Some(lease))
            } else { Ok(()) };
            if let Err(error) = &result { eprintln!("Physical playback access: {error}"); }
            if stream.write_all(&[u8::from(result.is_ok())]).is_err() { break; }
            continue;
        }
        if operation[0] == b'C' && ready {
            let cookie = reconnect::Epoch::read(user, user_uid).and_then(|epoch| {
                if Some(&epoch.policy) != policy.as_ref() || !auth::account_allowed(user) {
                    tickets.lock().unwrap().clear();
                    return Err("Account policy changed".into());
                }
                tickets.lock().unwrap().issue(epoch, Instant::now())
            });
            match cookie {
                Ok(cookie) => {
                    if stream
                        .write_all(&[1])
                        .and_then(|()| stream.write_all(&cookie.id.to_le_bytes()))
                        .and_then(|()| stream.write_all(&cookie.random))
                        .is_err()
                    {
                        break;
                    }
                }
                Err(error) => {
                    eprintln!("Reconnect grant unavailable: {error}");
                    let _ = stream.write_all(&[0]);
                }
            }
            continue;
        }
        let result = match operation[0] {
            b'P' if !prepared => seat
                .protect()
                .and_then(|()| super::session::prepare(user, user_uid))
                .map(|screen| {
                    let mut epoch = wallet_epoch.lock().unwrap();
                    *epoch = epoch.wrapping_add(1);
                    login_screen = screen;
                    if let Some(login) = wallet_login.take() {
                        login.complete(user, user_uid);
                    }
                    prepared = true;
                    resumed_epoch = None;
                    let _ = stream.set_read_timeout(None);
                    sleep_inhibitor = crate::wallet::inhibit_sleep(
                        "com.flufflinux.FNRDP.Host",
                        "An authenticated remote desktop is active",
                    );
                }),
            b'R' if prepared && !ready => super::remote_login::Login::open(user).and_then(|login| {
                super::session::remote_ready(user_uid)?;
                remote_login = Some(login);
                if let Some(mut screen) = login_screen.take() {
                    screen.complete();
                }
                storage = match super::storage::Lease::acquire(storage_access.clone(), user_uid) {
                    Ok(lease) => Some(lease),
                    Err(error) => { eprintln!("Removable storage access unavailable: {error}"); None }
                };
                ready = true;
                switch_watch = match super::session_exit::SwitchWatch::start(user, user_uid) {
                    Ok(watch) => Some(watch),
                    Err(error) => { eprintln!("Switch User lifecycle observer: {error}"); None }
                };
                seat.release();
                Ok(())
            }),
            b'L' | b'D' if prepared => {
                storage.take();
                super::session::lock(user_uid).map(|()| {
                    locked = true;
                    let recover = operation[0] == b'D' && ready;
                    if recover {
                        // ARC resumes the same logical RDP session for two minutes.
                        // Its proof has no password, so retain the unlocked wallet
                        // only for that existing bounded reconnect grant.
                        let epoch = wallet_epoch.clone();
                        let expected = *epoch.lock().unwrap();
                        thread::spawn(move || {
                            thread::sleep(reconnect::WINDOW);
                            let epoch = epoch.lock().unwrap();
                            if *epoch == expected && !super::session::owns_physical_console(user_uid) {
                                super::wallet_login::lock(user_uid);
                            }
                        });
                        tickets.lock().unwrap().detach(Instant::now());
                    } else {
                        let mut epoch = wallet_epoch.lock().unwrap();
                        *epoch = epoch.wrapping_add(1);
                        super::wallet_login::lock(user_uid);
                        tickets.lock().unwrap().clear();
                    }
                    seat.release();
                })
            },
            _ => Err("Invalid desktop login transition".into()),
        };
        if let Err(e) = &result {
            eprintln!("Desktop login: {e}");
        }
        if stream.write_all(&[u8::from(result.is_ok())]).is_err() || result.is_err() || locked {
            break;
        }
    }
    drop(storage);
    if prepared && !locked {
        let _ = super::session::lock(user_uid);
        let mut epoch = wallet_epoch.lock().unwrap();
        *epoch = epoch.wrapping_add(1);
        super::wallet_login::lock(user_uid);
        tickets.lock().unwrap().clear();
    }
    cancel_pending_wallet_resume(wallet_epoch, resumed_epoch, user_uid);
    drop(physical_cameras);
    drop(physical_audio);
    drop(sleep_inhibitor);
    drop(switch_watch);
    drop(remote_login);
    drop(login_screen);
    seat.release();
    accepted
}
fn cancel_pending_wallet_resume(epoch: &Mutex<u64>, expected: Option<u64>, uid: u32) {
    if let Some(expected) = expected {
        let epoch = epoch.lock().unwrap();
        if *epoch == expected && !super::session::owns_physical_console(uid) {
            super::wallet_login::lock(uid);
        }
    }
}
pub fn run(user: &str) -> Result<(), String> {
    if unsafe { geteuid() } != 0 || !auth::valid_user(user) {
        return Err("Seat guard requires its system service".into());
    }
    let user_uid = uid(user, false)?;
    if user_uid < 1000 {
        return Err("A regular desktop account is required".into());
    }
    super::audio::physical::cleanup(user)?;
    let printer_user = user.to_owned();
    thread::spawn(move || {
        if let Err(e) = super::devices::printing::broker(&printer_user, user_uid) {
            eprintln!("Printer account broker: {e}");
        }
    });
    let path = format!("/run/fnrdp-host-auth-{user}/auth.sock");
    let path = Path::new(&path);
    if path.exists() {
        fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    let listener = UnixListener::bind(path).map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    if unsafe { chown(c.as_ptr(), user_uid, uid(user, true)?) } != 0 {
        return Err("Cannot protect the local authentication socket".into());
    }
    let admissions = Arc::new(super::ownership::Admissions::default());
    let tickets = Arc::new(Mutex::new(reconnect::Tickets::default()));
    let wallet_epoch = Arc::new(Mutex::new(0));
    let audio_access = Arc::new(Mutex::new(super::audio::physical::AccessState::default()));
    super::camera::access::cleanup(user)?;
    let camera_access = Arc::new(Mutex::new(super::camera::access::AccessState::default()));
    let storage_access = Arc::new(Mutex::new(super::storage::Access::default()));
    if let Err(error) = super::storage::start(user, user_uid, storage_access.clone()) {
        eprintln!("Removable storage authorization broker unavailable: {error}");
    }
    eprintln!("Local PAM account broker ready; physical input belongs to the shared seat service");
    loop {
        if let Ok((stream, _)) = listener.accept() {
            if let Some(permit) = admissions.enter() {
                let user = user.to_owned();
                let tickets = tickets.clone();
                let wallet_epoch = wallet_epoch.clone();
                let audio_access = audio_access.clone();
                let camera_access = camera_access.clone();
                let storage_access = storage_access.clone();
                thread::spawn(move || {
                    let _permit = permit;
                    authenticate(stream, &user, user_uid, &tickets, &wallet_epoch, &audio_access, &camera_access, &storage_access);
                });
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unprepared_login_does_not_send_a_desktop_disconnect() {
        let (stream, mut broker) = UnixStream::pair().unwrap();
        broker.set_nonblocking(true).unwrap();
        let mut login = Login { stream, prepared: false };
        login.disconnected(false);
        login.disconnected(true);
        let mut byte = [0];
        assert_eq!(broker.read(&mut byte).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    }

    #[test]
    fn only_successfully_prepared_logins_send_lock_or_recovery_requests() {
        for (accepted, recover) in [(false, false), (true, false), (true, true)] {
            let (stream, mut broker) = UnixStream::pair().unwrap();
            let worker = thread::spawn(move || {
                let mut operation = [0];
                broker.read_exact(&mut operation).unwrap();
                assert_eq!(operation, [b'P']);
                broker.write_all(&[u8::from(accepted)]).unwrap();
                if accepted {
                    broker.read_exact(&mut operation).unwrap();
                    assert_eq!(operation, [if recover { b'D' } else { b'L' }]);
                    broker.write_all(&[1]).unwrap();
                } else {
                    assert_eq!(broker.read(&mut operation).unwrap(), 0);
                }
            });
            let mut login = Login { stream, prepared: false };
            assert_eq!(login.prepare().is_ok(), accepted);
            login.disconnected(recover);
            drop(login);
            worker.join().unwrap();
        }
    }
}
