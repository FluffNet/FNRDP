//! Opt-in decoded-frame measurements against tests/live/GraphicsMotion.qml.
use super::*;
struct Decoded {
    width: i32,
    height: i32,
    stride: usize,
    pixels: Vec<u8>,
    images: Vec<crate::presentation::Image>,
}
impl Decoded {
    fn pixel(&self, x: usize, y: usize, channel: usize) -> u8 {
        if self.images.is_empty() { return self.pixels[y*self.stride+x*4+channel]; }
        self.images.iter().find_map(|i| {
            let (x,y)=(x.checked_sub(i.x as usize)?,y.checked_sub(i.y as usize)?);
            (x < i.width as usize && y < i.height as usize).then(|| i.pixels[(y*i.width as usize+x)*4+channel])
        }).unwrap_or(0)
    }
}
static DECODED: std::sync::Mutex<Option<Decoded>> = std::sync::Mutex::new(None);
static TRANSPORT: std::sync::Mutex<Option<crate::transport::Session>> = std::sync::Mutex::new(None);
unsafe extern "C" fn paint(context: *mut Context) -> i32 {
    unsafe {
        let gdi = &*(*context).gdi;
        if !gdi.primary_buffer.is_null() && gdi.width > 0 && gdi.height > 0 {
            *DECODED.lock().unwrap() = Some(Decoded {
                width: gdi.width,
                height: gdi.height,
                stride: gdi.stride as usize,
                pixels: std::slice::from_raw_parts(
                    gdi.primary_buffer,
                    gdi.stride as usize * gdi.height as usize,
                )
                .to_vec(),
                images: Vec::new(),
            });
        }
    }
    1
}
unsafe extern "C" fn begin(context: *mut Context) -> i32 {
    unsafe {
        (*(*(*(*(*context).gdi).primary).hdc).hwnd)
            .invalid
            .as_mut()
            .unwrap()
            .null = 1;
    }
    1
}
unsafe extern "C" fn resize(context: *mut Context) -> i32 {
    unsafe {
        gdi_resize(
            (*context).gdi,
            freerdp_settings_get_uint32((*context).settings, FreeRDP_DesktopWidth),
            freerdp_settings_get_uint32((*context).settings, FreeRDP_DesktopHeight),
        )
    }
}

unsafe extern "C" fn connected(instance: *mut Instance) -> i32 {
    unsafe {
        if gdi_init(instance, PIXEL_FORMAT_BGRX32) == 0 {
            return 0;
        }
        (*(*(*instance).context).update).BeginPaint = Some(begin);
        (*(*(*instance).context).update).EndPaint = Some(paint);
        (*(*(*instance).context).update).DesktopResize = Some(resize);
    }
    1
}
unsafe extern "C" fn preparing(instance: *mut Instance) -> i32 {
    unsafe {
        let context = (*instance).context;
        TRANSPORT.lock().unwrap().take();
        *TRANSPORT.lock().unwrap() = crate::transport::Session::client(context);
        (PubSub_Subscribe(
            (*context).pubSub,
            c"ChannelConnected".as_ptr(),
            freerdp_client_OnChannelConnectedEventHandler
                as unsafe extern "C" fn(*mut c_void, *const ChannelEvent),
        ) >= 0
            && PubSub_Subscribe(
                (*context).pubSub,
                c"ChannelDisconnected".as_ptr(),
                freerdp_client_OnChannelDisconnectedEventHandler
                    as unsafe extern "C" fn(*mut c_void, *const ChannelEvent),
            ) >= 0) as i32
    }
}
unsafe extern "C" fn new(instance: *mut Instance, _: *mut Context) -> i32 {
    unsafe {
        if !crate::native_graphics::client::register((*(*instance).context).settings) {
            return 0;
        }
        (*instance).PreConnect = Some(preparing);
        (*instance).PostConnect = Some(connected);
    }
    1
}
fn counter(_: *mut Context) -> Option<u16> {
    counter_at(0)
}
fn counter_at(left: usize) -> Option<u16> {
    let decoded = DECODED.lock().unwrap();
    let frame = decoded.as_ref()?;
    if frame.width < (left + 256) as i32 || frame.height < 100 {
        return None;
    }
    let pixel = |x: usize, y: usize| frame.pixel(left+x,y,0);
    let mut tick = 0;
    for bit in 0..16 {
        let upper = pixel(26 + bit * 12, 28);
        let lower = pixel(26 + bit * 12, 52);
        if (36..220).contains(&upper) || (36..220).contains(&lower) {
            return None;
        }
        let a = upper > 128;
        if a == (lower > 128) {
            return None;
        }
        if a {
            tick |= 1 << bit;
        }
    }
    Some(tick)
}
fn screenshot(_: *mut Context) {
    if let Ok(path) = std::env::var("FNRDP_GFX_TEST_SCREENSHOT") {
        let decoded = DECODED.lock().unwrap();
        if let Some(frame) = decoded.as_ref() {
            let mut pixels = if frame.images.is_empty() {frame.pixels.clone()} else {
                crate::presentation::Snapshot::new(frame.width as u32,frame.height as u32,frame.images.clone()).region(0,0,0,0,0).unwrap().pixels.as_ref().clone()
            };
            for p in pixels.chunks_exact_mut(4) {
                p[3] = 255;
            }
            std::fs::write(
                path,
                crate::rdp::Image::new(frame.width, frame.height, &pixels).encode(1),
            )
            .unwrap();
        }
    }
}
#[test]
#[ignore = "requires the authorized live host, account and GraphicsMotion.qml fixture"]
fn live_graphics_motion_and_input() {
    live_graphics(true);
}
#[test]
#[ignore = "requires an authorized live host and account; checks 75 seconds of UDP graphics"]
fn live_graphics_transport_stability() {
    live_graphics(false);
}
fn live_graphics(motion: bool) {
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _serial = SERIAL.lock().unwrap();
    *DECODED.lock().unwrap() = None;
    unsafe {
        let host = std::env::var("FNRDP_HOST_TEST_ADDRESS").unwrap();
        let user = std::env::var("FNRDP_HOST_TEST_USER").unwrap();
        let secret = CString::new(std::env::var("FNRDP_HOST_TEST_SECRET").unwrap()).unwrap();
        let mode = std::env::var("FNRDP_GFX_TEST_MODE").unwrap_or("AVC444".into());
        let mut entry: Entry = zero();
        entry.Size = std::mem::size_of::<Entry>() as u32;
        entry.Version = RDP_CLIENT_INTERFACE_VERSION;
        entry.ContextSize = std::mem::size_of::<ClientContext>() as u32;
        entry.ClientNew = Some(new);
        let context = freerdp_client_context_new(&mut entry);
        assert!(!context.is_null());
        crate::rdp::drive::install();
        let mut arguments = vec![
            "motion-probe".into(),
            format!("/v:{host}"),
            format!("/u:{user}"),
            format!(
                "/sec:{}",
                std::env::var("FNRDP_HOST_TEST_SECURITY").unwrap_or("nla".into())
            ),
            "/auth-pkg-list:!kerberos,!u2u".into(),
            "/cert:ignore".into(),
            "/gdi:sw".into(),
            format!(
                "/size:{}",
                std::env::var("FNRDP_GFX_TEST_SIZE").unwrap_or("1280x800".into())
            ),
            "/log-level:WARN".into(),
        ];
        if mode != "legacy" {
            arguments.push(format!("/gfx:{mode}"));
        }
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
        freerdp_settings_set_string(settings, FreeRDP_Password, secret.as_ptr());
        if std::env::var("FNRDP_GFX_TEST_MONITORS").as_deref() == Ok("2") {
            let screens = crate::json::J::parse(br#"[
                {"name":"primary","x":0,"y":0,"width":2560,"height":1440,"primary":true,"scale":1,"refreshRate":60},
                {"name":"secondary","x":2560,"y":0,"width":1920,"height":1080,"primary":false,"scale":1,"refreshRate":60}
            ]"#).unwrap();
            let layout = crate::rdp::monitors::build(&screens);
            assert!(crate::rdp::monitors::configure(settings, &layout));
        }
        freerdp_settings_set_bool(settings, FreeRDP_NSCodec, 1);
        if mode == "legacy" {
            // FreeRDP may enable GFX by default. Omitting /gfx alone does not
            // exercise a client that lacks the graphics pipeline capability.
            freerdp_settings_set_bool(settings, FreeRDP_SupportGraphicsPipeline, 0);
            assert_eq!(
                freerdp_settings_get_bool(settings, FreeRDP_SupportGraphicsPipeline),
                0
            );
        }
        let instance = (*context).instance;
        assert_ne!(freerdp_connect(instance), 0);
        println!("READY: start GraphicsMotion.qml on {user}'s remote desktop");
        let pump = || {
            let mut handles = [ptr::null_mut(); 64];
            let count = freerdp_get_event_handles(context, handles.as_mut_ptr(), 63);
            assert!((1..=63).contains(&count));
            let ready = crate::native_graphics::client::ready(context);
            if let Some(ready) = &ready {
                handles[count as usize] = ready.handle();
            }
            WaitForMultipleObjects(count + u32::from(ready.is_some()), handles.as_ptr(), 0, 3);
            assert_ne!(
                freerdp_check_event_handles(context),
                0,
                "Graphics connection ended"
            );
            if let Some(transport) = &*TRANSPORT.lock().unwrap() {
                assert!(transport.poll(true), "UDP graphics failed");
            }
            if let Some(frame) = crate::native_graphics::client::take_frame(context) {
                let id = frame.id;
                *DECODED.lock().unwrap() = Some(Decoded {
                    width: frame.width as i32,
                    height: frame.height as i32,
                    stride: frame.width as usize * 4,
                    pixels: Vec::new(),
                    images: frame.images,
                });
                crate::native_graphics::client::acknowledge(context, id);
            }
        };
        if !motion {
            let started = Instant::now();
            let mut verified = false;
            while started.elapsed() < Duration::from_secs(75) {
                pump();
                if started.elapsed() >= Duration::from_secs(10) {
                    assert!(
                        TRANSPORT
                            .lock()
                            .unwrap()
                            .as_ref()
                            .is_some_and(|t| t.active()),
                        "Enhanced transport did not remain active"
                    );
                    if !verified {
                        println!("UDP_STABILITY_ACTIVE=true");
                        verified = true;
                    }
                }
            }
            assert!(
                DECODED.lock().unwrap().as_ref().is_some_and(|frame| {
                    frame.pixels.chunks_exact(4).chain(frame.images.iter().flat_map(|i| i.pixels.chunks_exact(4)))
                        .any(|p| p[..3].iter().any(|v| *v > 32))
                }),
                "The transport stayed connected without a visible desktop"
            );
            screenshot(context);
            println!("UDP_STABILITY_SECONDS=75; VISIBLE_DESKTOP=true");
            freerdp_disconnect(instance);
            TRANSPORT.lock().unwrap().take();
            gdi_free(instance);
            freerdp_client_context_free(context);
            return;
        }
        let ready = Instant::now();
        while ready.elapsed() < Duration::from_secs(60) && counter(context).is_none() {
            pump();
        }
        screenshot(context);
        assert!(counter(context).is_some(), "Motion fixture did not arrive");
        let warm = Instant::now();
        while warm.elapsed() < Duration::from_secs(3) {
            pump();
        }
        let start = Instant::now();
        let mut previous = counter(context);
        let mut previous_secondary = counter_at(2560);
        let mut secondary_changes = 0;
        let first_presented = crate::native_graphics::client::status()["presentedFrames"].int();
        let mut changes = 0;
        let mut gaps = Vec::new();
        let mut last = Instant::now();
        while start.elapsed() < Duration::from_secs(15) {
            pump();
            if let Some(tick) = counter_at(2560) {
                if previous_secondary != Some(tick) {
                    secondary_changes += 1;
                    previous_secondary = Some(tick);
                }
            }
            if let Some(tick) = counter(context) {
                if previous != Some(tick) {
                    let now = Instant::now();
                    gaps.push(now.duration_since(last).as_secs_f64() * 1000.0);
                    last = now;
                    previous = Some(tick);
                    changes += 1;
                }
            }
        }
        gaps.sort_by(f64::total_cmp);
        let seconds = start.elapsed().as_secs_f64();
        let fps = changes as f64 / seconds;
        let p95 = gaps.get(gaps.len() * 95 / 100).copied().unwrap_or(0.0);
        screenshot(context);
        println!("MOTION mode={mode} decoded_fps={fps:.2} inter_frame_p95_ms={p95:.2}");
        let presented =
            crate::native_graphics::client::status()["presentedFrames"].int() - first_presented;
        println!(
            "NATIVE_PRESENTED_FPS={:.2} SECONDARY_MOTION_FPS={:.2}",
            presented as f64 / seconds,
            secondary_changes as f64 / seconds
        );
        freerdp_input_send_mouse_event((*context).input, 0x800, 640, 400);
        freerdp_input_send_mouse_event((*context).input, 0x9000, 640, 400);
        freerdp_input_send_mouse_event((*context).input, 0x1000, 640, 400);
        let focused = Instant::now();
        while focused.elapsed() < Duration::from_millis(300) {
            pump();
        }
        let color = || {
            let decoded = DECODED.lock().unwrap();
            let frame = decoded.as_ref().unwrap();
            let at = (frame.height as usize - 32) * frame.stride + 24 * 4;
            frame.pixel((at%frame.stride)/4,at/frame.stride,1) > frame.pixel((at%frame.stride)/4,at/frame.stride,2)
        };
        let mut latency = Vec::new();
        for _ in 0..6 {
            let old = color();
            let sent = Instant::now();
            freerdp_input_send_keyboard_event_ex((*context).input, 1, 0, 0x1e);
            freerdp_input_send_keyboard_event_ex((*context).input, 0, 0, 0x1e);
            while sent.elapsed() < Duration::from_secs(3) && color() == old {
                pump();
            }
            assert_ne!(color(), old, "Keyboard marker never changed");
            latency.push(sent.elapsed().as_secs_f64() * 1000.0);
        }
        println!(
            "MEASURE mode={mode} decoded_fps={fps:.2} inter_frame_p95_ms={p95:.2} key_to_decoded_pixel_ms={latency:?}"
        );
        println!(
            "UDP_GRAPHICS_ACTIVE={}",
            TRANSPORT
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|t| t.active())
        );
        assert!(changes > 30, "Too few decoded motion frames");
        freerdp_input_send_keyboard_event_ex((*context).input, 1, 0, 0x39);
        freerdp_input_send_keyboard_event_ex((*context).input, 0, 0, 0x39);
        let settled = Instant::now();
        while settled.elapsed() < Duration::from_millis(500) {
            pump();
        }
        let mut idle = Vec::new();
        for _ in 0..4 {
            let old = color();
            let sent = Instant::now();
            freerdp_input_send_keyboard_event_ex((*context).input, 1, 0, 0x1e);
            freerdp_input_send_keyboard_event_ex((*context).input, 0, 0, 0x1e);
            while color() == old && sent.elapsed() < Duration::from_secs(3) {
                pump();
            }
            assert_ne!(color(), old, "Static desktop input did not arrive");
            idle.push(sent.elapsed().as_secs_f64() * 1000.0);
        }
        println!("IDLE mode={mode} key_to_decoded_pixel_ms={idle:?}");
        if std::env::var("FNRDP_GFX_TEST_MONITORS").as_deref() == Ok("2") {
            freerdp_input_send_mouse_event((*context).input, 0x800, 3200, 400);
            freerdp_input_send_mouse_event((*context).input, 0x9000, 3200, 400);
            freerdp_input_send_mouse_event((*context).input, 0x1000, 3200, 400);
            let focused = Instant::now();
            while focused.elapsed() < Duration::from_millis(300) {
                pump();
            }
            let secondary = || {
                let decoded = DECODED.lock().unwrap();
                let frame = decoded.as_ref().unwrap();
                let at = 1048 * frame.stride + 2584 * 4;
                frame.pixel((at%frame.stride)/4,at/frame.stride,1) > frame.pixel((at%frame.stride)/4,at/frame.stride,2)
            };
            let previous = secondary();
            freerdp_input_send_keyboard_event_ex((*context).input, 1, 0, 0x1e);
            freerdp_input_send_keyboard_event_ex((*context).input, 0, 0, 0x1e);
            let sent = Instant::now();
            while secondary() == previous && sent.elapsed() < Duration::from_secs(3) {
                pump();
            }
            assert_ne!(
                secondary(),
                previous,
                "Secondary monitor keyboard/pointer input did not arrive"
            );
            println!("SECONDARY_MONITOR_INPUT=true");
        }
        screenshot(context);
        freerdp_input_send_keyboard_event_ex((*context).input, 1, 0, 0x39);
        freerdp_input_send_keyboard_event_ex((*context).input, 0, 0, 0x39);
        freerdp_disconnect(instance);
        TRANSPORT.lock().unwrap().take();
        gdi_free(instance);
        freerdp_client_context_free(context);
    }
}
