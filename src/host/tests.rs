//! Explicit live probe; never runs as part of ordinary unit tests.
use super::*;
#[test]
fn capture_clock_avoids_a_second_limiter_but_keeps_the_client_ceiling() {
    assert!(source_paces_frames(true,false,60.0,[60.0].into_iter()));
    assert!(source_paces_frames(true,false,170.0,[170.0,75.0].into_iter()));
    assert!(!source_paces_frames(true,false,60.0,[120.0].into_iter()));
    assert!(!source_paces_frames(true,true,60.0,[60.0].into_iter()));
    assert!(!source_paces_frames(true,false,60.0,[].into_iter()));
    assert!(!source_paces_frames(false,false,60.0,[60.0].into_iter()));
    assert!(!source_paces_frames(true,false,60.0,[f64::NAN].into_iter()));
}
#[test]
fn refresh_clock_preserves_phase_through_jitter_but_never_bursts_after_idle() {
    let start = Instant::now();
    let period = Duration::from_secs_f64(1.0 / 60.05);
    let mut phase = start;
    for frame in 1..=120 {
        let due = start + period * frame;
        phase = frame_timestamp(phase, due + Duration::from_micros(800), period);
        assert_eq!(phase, due);
    }
    let later = start + Duration::from_secs(10);
    assert_eq!(frame_timestamp(phase, later, period), later);
    assert_eq!(frame_timestamp(later, later, period), later);
}
#[test]
fn desktop_bounds() {
    assert!(valid_size(3840, 2160));
    assert!(valid_size(7680, 2160));
    assert!(!valid_size(0, 1080));
    assert!(!valid_size(u32::MAX, 1080));
    assert!(!valid_size(16384, 16384));
}
unsafe extern "C" fn client_new(instance: *mut Instance, _: *mut Context) -> i32 {
    unsafe {
        (*instance).PostConnect = Some(client_connected);
        1
    }
}
unsafe extern "C" fn client_connected(instance: *mut Instance) -> i32 {
    unsafe { gdi_init(instance, PIXEL_FORMAT_BGRX32) }
}
#[test]
#[ignore = "requires the authorized live TLS host; deliberately breaks its own test socket"]
fn live_tls_cookie_recovers_without_password_and_rejects_replay() {
    use std::{
        io,
        net::{Shutdown, TcpListener, TcpStream},
        sync::mpsc,
        thread,
    };
    unsafe fn connect(
        address: &str,
        user: &str,
        password: &str,
        cookie: Option<&reconnect::Cookie>,
    ) -> *mut Context {
        unsafe {
            let mut entry: Entry = zero();
            entry.Size = std::mem::size_of::<Entry>() as u32;
            entry.Version = RDP_CLIENT_INTERFACE_VERSION;
            entry.ContextSize = std::mem::size_of::<ClientContext>() as u32;
            entry.ClientNew = Some(client_new);
            let context = freerdp_client_context_new(&mut entry);
            assert!(!context.is_null());
            let args = [
                "tls-reconnect-probe".into(),
                format!("/v:{address}"),
                format!("/u:{user}"),
                "/sec:tls".into(),
                "/cert:ignore".into(),
                "/gdi:sw".into(),
                "/size:1000x700".into(),
                "/log-level:ERROR".into(),
            ];
            let args = args
                .iter()
                .map(|s: &String| CString::new(s.as_str()).unwrap())
                .collect::<Vec<_>>();
            let mut argv = args
                .iter()
                .map(|s| s.as_ptr().cast_mut())
                .collect::<Vec<_>>();
            assert_eq!(
                freerdp_client_settings_parse_command_line(
                    (*context).settings,
                    argv.len() as i32,
                    argv.as_mut_ptr(),
                    0
                ),
                0
            );
            let secret = CString::new(password).unwrap();
            freerdp_settings_set_string((*context).settings, FreeRDP_Password, secret.as_ptr());
            if let Some(cookie) = cookie {
                let slot = freerdp_settings_get_pointer(
                    (*context).settings,
                    FreeRDP_ServerAutoReconnectCookie,
                )
                .cast_mut()
                .cast::<HostReconnectCookie>();
                (*slot).cbLen = 28;
                (*slot).version = 1;
                (*slot).logonId = cookie.id;
                (*slot).arcRandomBits = cookie.random;
            }
            assert_ne!(
                freerdp_connect((*context).instance),
                0,
                "TLS connection must establish"
            );
            context
        }
    }
    unsafe fn pump(context: *mut Context, milliseconds: u64) {
        unsafe {
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(milliseconds) {
                let mut handles = [ptr::null_mut(); 32];
                let count = freerdp_get_event_handles(context, handles.as_mut_ptr(), 32);
                assert!((1..=32).contains(&count));
                WaitForMultipleObjects(count, handles.as_ptr(), 0, 20);
                assert_ne!(
                    freerdp_check_event_handles(context),
                    0,
                    "Recovery must keep the TLS desktop usable"
                );
            }
        }
    }
    unsafe fn cookie(context: *mut Context) -> Option<reconnect::Cookie> {
        unsafe {
            let slot = freerdp_settings_get_pointer(
                (*context).settings,
                FreeRDP_ServerAutoReconnectCookie,
            )
            .cast::<HostReconnectCookie>();
            (!slot.is_null() && (*slot).cbLen == 28).then(|| reconnect::Cookie {
                id: (*slot).logonId,
                random: (*slot).arcRandomBits,
            })
        }
    }
    unsafe fn close(context: *mut Context) {
        unsafe {
            freerdp_disconnect((*context).instance);
            gdi_free((*context).instance);
            freerdp_client_context_free(context);
        }
    }
    unsafe fn wait_for_cookie(
        context: *mut Context,
        previous: Option<&reconnect::Cookie>,
    ) -> reconnect::Cookie {
        let start = Instant::now();
        loop {
            if let Some(current) = unsafe { cookie(context) }
                && previous.is_none_or(|old| old.random != current.random)
            {
                return current;
            }
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "Authenticated desktop must issue a fresh ARC cookie, including cold startup"
            );
            unsafe { pump(context, 100) };
        }
    }
    let address = std::env::var("FNRDP_HOST_TEST_ADDRESS").unwrap();
    let user = std::env::var("FNRDP_HOST_TEST_USER").unwrap();
    let secret = crate::crypto::Secret(
        std::env::var("FNRDP_HOST_TEST_SECRET")
            .unwrap()
            .into_bytes(),
    );
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    let local = proxy.local_addr().unwrap().to_string();
    let (sender, receiver) = mpsc::channel();
    let target = if address.contains(':') {
        address.clone()
    } else {
        format!("{address}:3389")
    };
    thread::spawn(move || {
        let (mut client, _) = proxy.accept().unwrap();
        let mut server = TcpStream::connect(target).unwrap();
        sender
            .send((client.try_clone().unwrap(), server.try_clone().unwrap()))
            .unwrap();
        let mut to_client = client.try_clone().unwrap();
        let mut from_server = server.try_clone().unwrap();
        thread::spawn(move || {
            let _ = io::copy(&mut from_server, &mut to_client);
            let _ = to_client.shutdown(Shutdown::Both);
        });
        let _ = io::copy(&mut client, &mut server);
        let _ = server.shutdown(Shutdown::Both);
    });
    unsafe {
        let initial = connect(&local, &user, secret.text(), None);
        let original = wait_for_cookie(initial, None);
        // No MCS disconnect: physically break this test's TLS transport.
        let (client, server) = receiver.recv().unwrap();
        client.shutdown(Shutdown::Both).unwrap();
        server.shutdown(Shutdown::Both).unwrap();
        close(initial);
        thread::sleep(Duration::from_secs(3));
        if let Ok(control) = std::env::var("FNRDP_HOST_TEST_REVOKE_CONTROL") {
            let root = std::path::Path::new(&control);
            std::fs::create_dir_all(root).unwrap();
            std::fs::write(
                root.join("ready"),
                b"TCP dropped; revoke the test account's grant now\n",
            )
            .unwrap();
            let start = Instant::now();
            while !root.join("continue").exists() {
                assert!(
                    start.elapsed() < Duration::from_secs(60),
                    "Revocation controller timed out"
                );
                thread::sleep(Duration::from_millis(100));
            }
            let denied = connect(&address, &user, "", Some(&original));
            pump(denied, 3000);
            assert_eq!(
                cookie(denied).unwrap().random,
                original.random,
                "Revoked grant must not complete authenticated logon"
            );
            println!("PASS: externally revoked cookie cannot authenticate with an empty password");
            close(denied);
            return;
        }
        let recovered = connect(&address, &user, "", Some(&original));
        let rotated = wait_for_cookie(recovered, Some(&original));
        pump(recovered, 4000);
        assert_ne!(
            original.random, rotated.random,
            "A cookie-only connection must complete logon and receive a new cookie"
        );
        let gdi = (*recovered).gdi;
        assert!(!gdi.is_null());
        let pixels = std::slice::from_raw_parts(
            (*gdi).primary_buffer,
            (*gdi).stride as usize * (*gdi).height as usize,
        );
        assert!(
            pixels
                .chunks_exact(4)
                .any(|p| p[0] > 32 || p[1] > 32 || p[2] > 32)
        );
        println!(
            "PASS: real TCP loss, empty password, authenticated desktop pixels and fresh ARC cookie"
        );
        // Match the application's explicit Cancel/Disconnect path. Merely
        // closing TCP without the user-requested MCS PDU is another link loss.
        freerdp_set_last_error_ex(
            recovered,
            FREERDP_ERROR_CONNECT_CANCELLED,
            c"tls-reconnect-probe".as_ptr(),
            c"live-test".as_ptr(),
            line!() as i32,
        );
        close(recovered);
        thread::sleep(Duration::from_secs(3));
        let replay = connect(&address, &user, "", Some(&original));
        pump(replay, 3000);
        let unchanged = cookie(replay).unwrap();
        assert_eq!(
            original.random, unchanged.random,
            "Replayed old ARC proof must not complete logon"
        );
        println!(
            "PASS: consumed old cookie rejected; only the isolated sign-in screen is available"
        );
        close(replay);
        thread::sleep(Duration::from_secs(3));
        let intentional = connect(&address, &user, "", Some(&rotated));
        pump(intentional, 3000);
        assert_eq!(
            cookie(intentional).unwrap().random,
            rotated.random,
            "Intentional client disconnect must revoke its latest cookie"
        );
        println!("PASS: intentional client disconnect revokes the newest cookie");
        close(intentional);
        thread::sleep(Duration::from_secs(3));
        let cached = connect(&address, &user, secret.text(), Some(&rotated));
        pump(cached, 3000);
        assert_eq!(
            cookie(cached).unwrap().random,
            rotated.random,
            "A rejected recovery cookie must not fall through to the client's cached password"
        );
        println!("PASS: revoked recovery requires explicit sign-in even with a cached password");
        close(cached);
    }
}
#[test]
#[ignore = "requires the authorized live FNRDP Host and account credentials"]
fn live_paused_output_and_refresh_resume_without_protocol_errors() {
    unsafe {
        let host = std::env::var("FNRDP_HOST_TEST_ADDRESS").unwrap();
        let user = std::env::var("FNRDP_HOST_TEST_USER").unwrap();
        let secret = CString::new(std::env::var("FNRDP_HOST_TEST_SECRET").unwrap()).unwrap();
        let mut entry: Entry = zero();
        entry.Size = std::mem::size_of::<Entry>() as u32;
        entry.Version = RDP_CLIENT_INTERFACE_VERSION;
        entry.ContextSize = std::mem::size_of::<ClientContext>() as u32;
        entry.ClientNew = Some(client_new);
        let context = freerdp_client_context_new(&mut entry);
        assert!(!context.is_null());
        let args = [
            "output-recovery-probe".into(),
            format!("/v:{host}"),
            format!("/u:{user}"),
            "/sec:nla".into(),
            "/auth-pkg-list:!kerberos,!u2u".into(),
            "/cert:ignore".into(),
            "/gdi:sw".into(),
            "/size:900x650".into(),
            "/log-level:WARN".into(),
        ]
        .map(|s| CString::new(s).unwrap());
        let mut argv = args
            .iter()
            .map(|s| s.as_ptr().cast_mut())
            .collect::<Vec<_>>();
        let settings = (*context).settings;
        assert_eq!(
            freerdp_client_settings_parse_command_line(
                settings,
                argv.len() as i32,
                argv.as_mut_ptr(),
                0
            ),
            0
        );
        freerdp_settings_set_string(settings, FreeRDP_Password, secret.as_ptr());
        freerdp_settings_set_bool(settings, FreeRDP_NSCodec, 1);
        let instance = (*context).instance;
        assert_ne!(freerdp_connect(instance), 0);
        let pump = |milliseconds| {
            let deadline = Instant::now() + Duration::from_millis(milliseconds);
            while Instant::now() < deadline {
                let mut handles = [ptr::null_mut(); 64];
                let count = freerdp_get_event_handles(context, handles.as_mut_ptr(), 64);
                assert!((1..=64).contains(&count));
                WaitForMultipleObjects(count, handles.as_ptr(), 0, 20);
                assert_ne!(
                    freerdp_check_event_handles(context),
                    0,
                    "Output control must not end the session"
                );
                assert_eq!(freerdp_error_info(instance), 0);
            }
        };
        pump(2000);
        let update = (*context.cast::<HostContext>()).update;
        let area = HostRectangle {
            left: 0,
            top: 0,
            right: 899,
            bottom: 649,
        };
        for cycle in 1..=3 {
            assert_ne!(
                (*update).SuppressOutput.unwrap()(context, 0, ptr::null()),
                0
            );
            assert_ne!((*update).RefreshRect.unwrap()(context, 1, &area), 0);
            pump(500);
            let gdi = (*context).gdi;
            assert!(!gdi.is_null());
            let pixels = std::slice::from_raw_parts_mut(
                (*gdi).primary_buffer,
                (*gdi).stride as usize * (*gdi).height as usize,
            );
            pixels.fill(0);
            assert_ne!((*update).SuppressOutput.unwrap()(context, 1, &area), 0);
            assert_ne!((*update).RefreshRect.unwrap()(context, 1, &area), 0);
            pump(2000);
            let gdi = (*context).gdi;
            let pixels = std::slice::from_raw_parts(
                (*gdi).primary_buffer,
                (*gdi).stride as usize * (*gdi).height as usize,
            );
            assert!(
                pixels
                    .chunks_exact(4)
                    .any(|p| p[0] > 32 || p[1] > 32 || p[2] > 32),
                "Resume must repaint the desktop"
            );
            println!("PASS pause/refresh/resume {cycle}: live pixels, no protocol error");
        }
        freerdp_disconnect(instance);
        gdi_free(instance);
        freerdp_client_context_free(context);
    }
}
#[test]
#[ignore = "requires the authorized host and a physical-console takeover during the test"]
fn live_takeover_delivers_server_reason() {
    live_terminal_disconnect(5);
}
#[test]
#[ignore = "requires the authorized live host and a controller stopping its worker service"]
fn live_host_stop_delivers_terminal_server_reason() {
    live_terminal_disconnect(1);
}
fn live_terminal_disconnect(expected_reason: u32) {
    unsafe {
        let host = std::env::var("FNRDP_HOST_TEST_ADDRESS").unwrap();
        let user = std::env::var("FNRDP_HOST_TEST_USER").unwrap();
        let secret = std::env::var("FNRDP_HOST_TEST_SECRET").unwrap_or_else(|_| {
            let mut secret = String::new();
            std::io::stdin().read_line(&mut secret).unwrap();
            secret.trim_end_matches(['\r', '\n']).to_string()
        });
        let secret = CString::new(secret).unwrap();
        let mut entry: Entry = zero();
        entry.Size = std::mem::size_of::<Entry>() as u32;
        entry.Version = RDP_CLIENT_INTERFACE_VERSION;
        entry.ContextSize = std::mem::size_of::<ClientContext>() as u32;
        entry.ClientNew = Some(client_new);
        let context = freerdp_client_context_new(&mut entry);
        assert!(!context.is_null());
        let args = [
            "takeover-probe".into(),
            format!("/v:{host}"),
            format!("/u:{user}"),
            "/sec:nla".into(),
            "/auth-pkg-list:!kerberos,!u2u".into(),
            "/cert:ignore".into(),
            "/gdi:sw".into(),
            "/size:1280x800".into(),
            "/log-level:WARN".into(),
        ]
        .map(|s| CString::new(s).unwrap());
        let mut argv = args
            .iter()
            .map(|s| s.as_ptr().cast_mut())
            .collect::<Vec<_>>();
        assert_eq!(
            freerdp_client_settings_parse_command_line(
                (*context).settings,
                argv.len() as i32,
                argv.as_mut_ptr(),
                0
            ),
            0
        );
        freerdp_settings_set_string((*context).settings, FreeRDP_Password, secret.as_ptr());
        freerdp_settings_set_bool((*context).settings, FreeRDP_NSCodec, 1);
        let instance = (*context).instance;
        assert_ne!(freerdp_connect(instance), 0);
        println!("READY for terminal server ending {expected_reason}");
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(40) {
            let mut handles = [ptr::null_mut(); 64];
            let count = freerdp_get_event_handles(context, handles.as_mut_ptr(), 64);
            assert!((1..=64).contains(&count));
            WaitForMultipleObjects(count, handles.as_ptr(), 0, 50);
            if freerdp_check_event_handles(context) == 0 {
                break;
            }
        }
        let code = freerdp_get_last_error(context);
        let reason = freerdp_error_info(instance);
        println!("Server ending result: code={code:#x}, reason={reason:#x}");
        freerdp_disconnect(instance);
        if !(*context).gdi.is_null() {
            gdi_free(instance);
        }
        freerdp_client_context_free(context);
        assert_eq!(
            reason, expected_reason,
            "The host must deliver its deliberate terminal reason before closing TLS"
        );
    }
}
#[test]
#[ignore = "requires the authorized live FNRDP Host and account credentials"]
fn live_rejects_invalid_credentials_and_security_downgrades() {
    unsafe {
        let host = std::env::var("FNRDP_HOST_TEST_ADDRESS").expect("Test host required");
        let user = std::env::var("FNRDP_HOST_TEST_USER").expect("Test account required");
        let password = std::env::var("FNRDP_HOST_TEST_SECRET").expect("Test secret required");
        let security = std::env::var("FNRDP_HOST_TEST_SECURITY").unwrap_or("nla".into());
        let other = if security == "tls" { "nla" } else { "tls" };
        for (name, account, secret, security) in [
            (
                "wrong-password",
                user.as_str(),
                "FNRDP-deliberately-invalid-test-password",
                security.as_str(),
            ),
            (
                "wrong-user",
                "fnrdp-no-such-user",
                password.as_str(),
                security.as_str(),
            ),
            (
                "wrong-security-mode",
                user.as_str(),
                password.as_str(),
                other,
            ),
            ("legacy-only", user.as_str(), password.as_str(), "rdp"),
        ] {
            let mut entry: Entry = zero();
            entry.Size = std::mem::size_of::<Entry>() as u32;
            entry.Version = RDP_CLIENT_INTERFACE_VERSION;
            entry.ContextSize = std::mem::size_of::<ClientContext>() as u32;
            entry.ClientNew = Some(client_new);
            let context = freerdp_client_context_new(&mut entry);
            assert!(!context.is_null());
            let arguments = [
                "host-security-probe".into(),
                format!("/v:{host}"),
                format!("/u:{account}"),
                format!("/sec:{security}"),
                "/cert:ignore".into(),
                "/gdi:sw".into(),
                "/size:1280x800".into(),
                "/log-level:ERROR".into(),
            ];
            let args = arguments
                .iter()
                .map(|s| CString::new(s.as_str()).unwrap())
                .collect::<Vec<_>>();
            let mut argv = args
                .iter()
                .map(|s| s.as_ptr().cast_mut())
                .collect::<Vec<_>>();
            let settings = (*context).settings;
            assert_eq!(
                freerdp_client_settings_parse_command_line(
                    settings,
                    argv.len() as i32,
                    argv.as_mut_ptr(),
                    0
                ),
                0
            );
            let secret = CString::new(secret).unwrap();
            freerdp_settings_set_string(settings, FreeRDP_Password, secret.as_ptr());
            let instance = (*context).instance;
            let connected = freerdp_connect(instance);
            if security == "tls"
                && matches!(name, "wrong-password" | "wrong-user")
                && connected != 0
            {
                let deadline = Instant::now() + Duration::from_secs(3);
                while Instant::now() < deadline {
                    let mut handles = [ptr::null_mut(); 32];
                    let count = freerdp_get_event_handles(context, handles.as_mut_ptr(), 32);
                    if count == 0 {
                        break;
                    }
                    WaitForMultipleObjects(count, handles.as_ptr(), 0, 30);
                    if freerdp_check_event_handles(context) == 0 {
                        break;
                    }
                }
                let cookie =
                    freerdp_settings_get_pointer(settings, FreeRDP_ServerAutoReconnectCookie)
                        .cast::<HostReconnectCookie>();
                assert!(
                    cookie.is_null() || (*cookie).cbLen == 0,
                    "Invalid credentials must not complete desktop logon"
                );
                println!(
                    "PASS {name}: only the isolated TLS sign-in screen, no authenticated logon"
                );
            } else {
                assert_eq!(connected, 0, "{name} must be rejected");
            }
            freerdp_disconnect(instance);
            if !(*context).gdi.is_null() {
                gdi_free(instance);
            }
            freerdp_client_context_free(context);
            println!("PASS rejected {name}");
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}
#[test]
#[ignore = "requires the authorized live FNRDP Host and account credentials"]
fn live_monitor_layouts_and_pixels() {
    unsafe {
        let host = std::env::var("FNRDP_HOST_TEST_ADDRESS").expect("Test host required");
        let user = std::env::var("FNRDP_HOST_TEST_USER").expect("Test account required");
        let password =
            CString::new(std::env::var("FNRDP_HOST_TEST_SECRET").expect("Test secret required"))
                .unwrap();
        let artifacts =
            std::env::var("FNRDP_HOST_TEST_ARTIFACTS").expect("Artifact directory required");
        let security = std::env::var("FNRDP_HOST_TEST_SECURITY").unwrap_or("nla".into());
        std::fs::create_dir_all(&artifacts).unwrap();
        for (name, positions, width, height) in [
            ("single", vec![(0, 0, 1280, 800, true)], 1280, 800),
            (
                "two-horizontal",
                vec![(0, 0, 1280, 800, true), (1280, 0, 1280, 800, false)],
                2560,
                800,
            ),
            (
                "negative-left",
                vec![(0, 0, 1280, 800, true), (-1280, 0, 1280, 800, false)],
                2560,
                800,
            ),
            (
                "two-vertical",
                vec![(0, 0, 1280, 800, true), (0, 800, 1280, 800, false)],
                1280,
                1600,
            ),
        ] {
            if name != "single" && std::env::var_os("FNRDP_HOST_TEST_SINGLE").is_some() {
                continue;
            }
            let mut entry: Entry = zero();
            entry.Size = std::mem::size_of::<Entry>() as u32;
            entry.Version = RDP_CLIENT_INTERFACE_VERSION;
            entry.ContextSize = std::mem::size_of::<ClientContext>() as u32;
            entry.ClientNew = Some(client_new);
            let context = freerdp_client_context_new(&mut entry);
            assert!(!context.is_null());
            let instance = (*context).instance;
            let arguments = [
                "host-probe".into(),
                format!("/v:{host}"),
                format!("/u:{user}"),
                format!("/sec:{security}"),
                "/cert:ignore".into(),
                "/gdi:sw".into(),
                format!("/size:{width}x{height}"),
                "/log-level:ERROR".into(),
            ];
            let args = arguments
                .iter()
                .map(|s| CString::new(s.as_str()).unwrap())
                .collect::<Vec<_>>();
            let mut argv = args
                .iter()
                .map(|s| s.as_ptr().cast_mut())
                .collect::<Vec<_>>();
            let settings = (*context).settings;
            assert_eq!(
                freerdp_client_settings_parse_command_line(
                    settings,
                    argv.len() as i32,
                    argv.as_mut_ptr(),
                    0
                ),
                0
            );
            freerdp_settings_set_string(settings, FreeRDP_Password, password.as_ptr());
            freerdp_settings_set_bool(settings, FreeRDP_NSCodec, 1);
            freerdp_settings_set_bool(settings, FreeRDP_SoftwareGdi, 1);
            let monitors = positions
                .iter()
                .map(|(x, y, w, h, primary)| {
                    let mut m: Monitor = zero();
                    m.x = *x;
                    m.y = *y;
                    m.width = *w;
                    m.height = *h;
                    m.is_primary = u32::from(*primary);
                    m.attributes.desktopScaleFactor = 100;
                    m.attributes.deviceScaleFactor = 100;
                    m.attributes.physicalWidth = 340;
                    m.attributes.physicalHeight = 210;
                    m
                })
                .collect::<Vec<_>>();
            assert_ne!(
                freerdp_settings_set_monitor_def_array_sorted(
                    settings,
                    monitors.as_ptr(),
                    monitors.len()
                ),
                0
            );
            freerdp_settings_set_bool(settings, FreeRDP_UseMultimon, i32::from(monitors.len() > 1));
            assert_ne!(freerdp_connect(instance), 0, "{name}: connection failed");
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                let mut handles = [ptr::null_mut(); 32];
                let n = freerdp_get_event_handles(context, handles.as_mut_ptr(), 32);
                assert!(n > 0);
                WaitForMultipleObjects(n, handles.as_ptr(), 0, 33);
                assert_ne!(
                    freerdp_check_event_handles(context),
                    0,
                    "{name}: connection ended before image"
                );
            }
            assert_eq!(
                freerdp_settings_get_uint32(settings, FreeRDP_SelectedProtocol),
                if security == "tls" { 1 } else { 2 }
            );
            let cookie = freerdp_settings_get_pointer(settings, FreeRDP_ServerAutoReconnectCookie)
                .cast::<HostReconnectCookie>();
            assert!(
                !cookie.is_null() && (*cookie).cbLen > 0,
                "A sign-in screen alone is not a successful desktop logon"
            );
            let gdi = (*context).gdi;
            assert!(!gdi.is_null());
            assert_eq!(((*gdi).width, (*gdi).height), (width, height));
            let bytes = std::slice::from_raw_parts(
                (*gdi).primary_buffer,
                width as usize * height as usize * 4,
            );
            assert!(
                bytes
                    .chunks_exact(4)
                    .any(|p| p[0] > 32 || p[1] > 32 || p[2] > 32),
                "{name}: black framebuffer"
            );
            let mut pixels = bytes.to_vec();
            for pixel in pixels.chunks_exact_mut(4) {
                pixel[3] = 255;
            }
            let png = crate::rdp::Image::new(width, height, &pixels).encode(1);
            std::fs::write(format!("{artifacts}/{name}.png"), png).unwrap();
            freerdp_disconnect(instance);
            gdi_free(instance);
            freerdp_client_context_free(context);
            println!(
                "PASS {name}: {width}x{height}, {} monitor(s), {security}, live pixels",
                monitors.len()
            );
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}

#[test]
#[ignore = "explicit VM-only UI fixture; holds a temporary output until its private stop file is created"]
fn live_file_ui_output_fixture() {
    let control = std::path::PathBuf::from(
        std::env::var("FNRDP_FILE_UI_CONTROL").expect("Private control folder required"),
    );
    assert!(control.is_dir());
    let mut desktop = Desktop::connect().unwrap();
    desktop
        .stream(0, 0, 1600, 1000, Some("FNRDP-file-tests"))
        .unwrap();
    let _ = Command::new("kscreen-doctor")
        .arg("output.Virtual-FNRDP-file-tests.enable")
        .status();
    std::fs::write(control.join("ready"), b"Temporary UI output ready\n").unwrap();
    let started = Instant::now();
    while !control.join("stop").exists() && started.elapsed() < Duration::from_secs(3600) {
        if let Ok(bytes) = std::fs::read(control.join("input.json")) {
            let command = J::parse(&bytes).unwrap();
            let _ = std::fs::remove_file(control.join("input.json"));
            match command["kind"].str() {
                "click" => {
                    desktop.mouse(0x9000, command["x"].int() as u16, command["y"].int() as u16);
                    desktop.mouse(0x1000, command["x"].int() as u16, command["y"].int() as u16);
                }
                "key" => {
                    let key = command["key"].int() as u32;
                    desktop.key(key, true);
                    desktop.key(key, false);
                }
                _ => panic!("Unknown fixture input"),
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
#[ignore = "explicit same-user Wayland clipboard fixture; private command directory required"]
fn live_file_clipboard_fixture() {
    let control = std::path::PathBuf::from(
        std::env::var("FNRDP_FILE_CLIPBOARD_CONTROL").expect("Private control folder required"),
    );
    assert!(control.is_dir());
    let mut clipboard = desktop::clipboard::Clipboard::new().unwrap();
    let started = Instant::now();
    let mut sequence = -1;
    std::fs::write(control.join("ready"), b"ready").unwrap();
    while !control.join("stop").exists() && started.elapsed() < Duration::from_secs(3600) {
        if let Some(content) = clipboard.poll() {
            let mut rows = Vec::new();
            for (mime, bytes) in content {
                let name = format!("data-{}.bin", rows.len());
                std::fs::write(control.join(&name), &bytes).unwrap();
                rows.push(J::obj([
                    ("mime", mime.into()),
                    ("path", name.into()),
                    ("size", (bytes.len() as i64).into()),
                    (
                        "sha256",
                        crate::crypto::hex(&crate::crypto::sha256(&bytes)).into(),
                    ),
                ]));
            }
            std::fs::write(control.join("clipboard.json"), J::Array(rows).encode()).unwrap();
        }
        if let Ok(bytes) = std::fs::read(control.join("command.json")) {
            if let Ok(command) = J::parse(&bytes) {
                let next = command["seq"].int();
                if next != sequence {
                    sequence = next;
                    let content = command["set"]
                        .map()
                        .into_iter()
                        .map(|(mime, path)| (mime, std::fs::read(path.str()).unwrap()))
                        .collect();
                    clipboard.set(content);
                    std::fs::write(control.join("done"), sequence.to_string()).unwrap();
                }
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[ignore = "explicit VM result check for Windows pixel clipboard pasted and saved in native Draw"]
fn live_file_image_roundtrip() {
    let root = std::path::PathBuf::from(std::env::var("FNRDP_IMAGE_QA_ROOT").unwrap());
    let source = std::fs::read(root.join("source/windows-pixels.png")).unwrap();
    let copied = std::fs::read(root.join("received/draw-pixels.png")).unwrap();
    let source_image = crate::rdp::Image::decode(&source, 1);
    let copied_image = crate::rdp::Image::decode(&copied, 1);
    assert_eq!((source_image.width, source_image.height), (256, 160));
    assert_eq!((copied_image.width, copied_image.height), (256, 160));
    assert_eq!(source_image.pixels, copied_image.pixels);
    let hash = crate::crypto::hex(&crate::crypto::sha256(&source_image.pixels));
    let result = J::obj([
        ("width", 256.into()),
        ("height", 160.into()),
        ("sourcePixelSha256", hash.clone().into()),
        ("pastedPixelSha256", hash.into()),
        ("equal", true.into()),
    ]);
    println!("{}", result.encode());
    std::fs::write(root.join("pixels-results.json"), result.encode()).unwrap();
}

#[test]
#[ignore = "explicit VM child for abrupt clipboard-controller death testing"]
fn live_file_view_crash_controller() {
    let control = std::path::PathBuf::from(std::env::var("FNRDP_FILE_CRASH_CONTROL").unwrap());
    let source = control.join("source.bin");
    std::fs::write(&source, b"12345678").unwrap();
    let cache = files::Cache::new().unwrap();
    let mut outgoing = files::Outgoing::default();
    outgoing
        .prepare(crate::launch::file_url(&source).as_bytes())
        .unwrap();
    let mut incoming = cache.begin(&outgoing.descriptors()).unwrap();
    incoming.next().unwrap();
    incoming.append(&8u64.to_le_bytes()).unwrap();
    incoming.next().unwrap();
    let view = file_view::View::start(cache.path()).unwrap();
    let uris = incoming.streaming_uris(view.path()).unwrap();
    std::fs::write(control.join("ready"), uris).unwrap();
    loop {
        std::thread::sleep(Duration::from_millis(100));
    }
}
#[test]
#[ignore = "requires same-user systemd/FUSE; kills only its own clipboard-controller child"]
fn live_file_view_crash_releases_native_copy_and_mount() {
    let control = std::path::PathBuf::from(std::env::var("FNRDP_FILE_CRASH_CONTROL").unwrap());
    assert!(control.is_dir());
    let _ = std::fs::remove_file(control.join("ready"));
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "host::tests::live_file_view_crash_controller",
            "--nocapture",
        ])
        .spawn()
        .unwrap();
    let started = Instant::now();
    while !control.join("ready").exists() {
        if started.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            panic!("Clipboard view did not start");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let url = std::fs::read_to_string(control.join("ready")).unwrap();
    let path = url.trim().strip_prefix("file://").unwrap();
    let mut reader = Command::new("cat")
        .arg(path)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(reader.try_wait().unwrap().is_none());
    let stopped = Instant::now();
    child.kill().unwrap();
    child.wait().unwrap();
    while reader.try_wait().unwrap().is_none() {
        if stopped.elapsed() > Duration::from_secs(5) {
            let _ = reader.kill();
            panic!("Native clipboard reader remained stuck after controller death");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mount = std::path::Path::new(path).ancestors().nth(2).unwrap();
    let check = Command::new("findmnt")
        .args(["--mountpoint"])
        .arg(mount)
        .output()
        .unwrap();
    assert!(
        !check.status.success(),
        "Dead clipboard controller left its view mounted"
    );
    let cache = files::Cache::new().unwrap();
    drop(cache);
    println!(
        "Abrupt clipboard controller death released its native reader and mount in {:.3} seconds",
        stopped.elapsed().as_secs_f64()
    );
}

#[test]
#[ignore = "explicit same-user Wayland clipboard ownership check"]
fn live_file_drop_fallback_never_pastes_a_replaced_selection() {
    let mut first=desktop::clipboard::Clipboard::new().unwrap();
    let files=b"file:///tmp/fnrdp-pinned-drop.7z\r\n";
    first.set(std::collections::BTreeMap::from([("text/uri-list".into(),files.to_vec())]));
    assert!(first.owns("text/uri-list",files));
    let mut replacement=desktop::clipboard::Clipboard::new().unwrap();
    replacement.set(std::collections::BTreeMap::from([("text/plain;charset=utf-8".into(),b"a different selection".to_vec())]));
    assert!(!first.owns("text/uri-list",files));
}
