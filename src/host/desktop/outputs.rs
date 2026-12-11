//! Isolated, version-negotiated KWin output protocol adapter.
use super::*;
use crate::json::J;
#[repr(C)]
union Argument {
    integer: i32,
    string: *const c_char,
    object: *mut c_void,
}
unsafe extern "C" {
    fn wl_proxy_add_dispatcher(
        proxy: *mut c_void,
        dispatcher: unsafe extern "C" fn(
            *const c_void,
            *mut c_void,
            u32,
            *const c_void,
            *mut c_void,
        ) -> i32,
        implementation: *const c_void,
        data: *mut c_void,
    ) -> i32;
    fn wl_proxy_get_user_data(proxy: *mut c_void) -> *mut c_void;
}
static MODE_EVENTS: [Message; 5] = [
    message(c"size", c"ii", ptr::null()),
    message(c"refresh", c"i", ptr::null()),
    message(c"preferred", c"", ptr::null()),
    message(c"removed", c"", ptr::null()),
    message(c"flags", c"19u", ptr::null()),
];
static MODE: Interface = Interface {
    name: c"kde_output_device_mode_v2".as_ptr(),
    version: 21,
    methods: 0,
    requests: ptr::null(),
    events: 5,
    signals: MODE_EVENTS.as_ptr(),
};
static MODE_TYPES: Types = Types([
    &MODE,
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
]);
static DEVICE_EVENTS: [Message; 36] = [
    message(c"geometry", c"iiiiissi", ptr::null()),
    message(c"current_mode", c"o", MODE_TYPES.0.as_ptr()),
    message(c"mode", c"n", MODE_TYPES.0.as_ptr()),
    message(c"done", c"", ptr::null()),
    message(c"scale", c"f", ptr::null()),
    message(c"edid", c"s", ptr::null()),
    message(c"enabled", c"i", ptr::null()),
    message(c"uuid", c"s", ptr::null()),
    message(c"serial_number", c"s", ptr::null()),
    message(c"eisa_id", c"s", ptr::null()),
    message(c"capabilities", c"u", ptr::null()),
    message(c"overscan", c"u", ptr::null()),
    message(c"vrr_policy", c"u", ptr::null()),
    message(c"rgb_range", c"u", ptr::null()),
    message(c"name", c"2s", ptr::null()),
    message(c"high_dynamic_range", c"3u", ptr::null()),
    message(c"sdr_brightness", c"3u", ptr::null()),
    message(c"wide_color_gamut", c"3u", ptr::null()),
    message(c"auto_rotate_policy", c"4u", ptr::null()),
    message(c"icc_profile_path", c"5s", ptr::null()),
    message(c"brightness_metadata", c"6uuu", ptr::null()),
    message(c"brightness_overrides", c"6iii", ptr::null()),
    message(c"sdr_gamut_wideness", c"6u", ptr::null()),
    message(c"color_profile_source", c"7u", ptr::null()),
    message(c"brightness", c"8u", ptr::null()),
    message(c"color_power_tradeoff", c"10u", ptr::null()),
    message(c"dimming", c"11u", ptr::null()),
    message(c"replication_source", c"13s", ptr::null()),
    message(c"ddc_ci_allowed", c"14u", ptr::null()),
    message(c"max_bits_per_color", c"15u", ptr::null()),
    message(c"max_bits_per_color_range", c"15uu", ptr::null()),
    message(c"automatic_max_bits_per_color_limit", c"15u", ptr::null()),
    message(c"edr_policy", c"16u", ptr::null()),
    message(c"sharpness", c"17u", ptr::null()),
    message(c"priority", c"18u", ptr::null()),
    message(c"auto_brightness", c"20u", ptr::null()),
];
static DEVICE_RELEASE: Message = message(c"release", c"21", ptr::null());
static DEVICE: Interface = Interface {
    name: c"kde_output_device_v2".as_ptr(),
    version: 21,
    methods: 1,
    requests: &DEVICE_RELEASE,
    events: 36,
    signals: DEVICE_EVENTS.as_ptr(),
};
static DEVICE_TYPES: Types = Types([
    &DEVICE,
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
]);
static DEVICE_REGISTRY_EVENTS: [Message; 2] = [
    message(c"finished", c"21", ptr::null()),
    message(c"output", c"21n", DEVICE_TYPES.0.as_ptr()),
];
static DEVICE_REGISTRY_STOP: Message = message(c"stop", c"21", ptr::null());
static DEVICE_REGISTRY: Interface = Interface {
    name: c"kde_output_device_registry_v2".as_ptr(),
    version: 21,
    methods: 1,
    requests: &DEVICE_REGISTRY_STOP,
    events: 2,
    signals: DEVICE_REGISTRY_EVENTS.as_ptr(),
};
static CONFIG_REQUESTS: [Message; 33] = [
    message(c"enable", c"oi", ptr::null()),
    message(c"mode", c"oo", ptr::null()),
    message(c"transform", c"oi", ptr::null()),
    message(c"position", c"oii", ptr::null()),
    message(c"scale", c"of", ptr::null()),
    message(c"apply", c"", ptr::null()),
    message(c"destroy", c"", ptr::null()),
    message(c"overscan", c"ou", ptr::null()),
    message(c"set_vrr_policy", c"ou", ptr::null()),
    message(c"set_rgb_range", c"ou", ptr::null()),
    message(c"set_primary_output", c"2o", ptr::null()),
    message(c"set_priority", c"3ou", ptr::null()),
    message(c"set_high_dynamic_range", c"4ou", ptr::null()),
    message(c"set_sdr_brightness", c"4ou", ptr::null()),
    message(c"set_wide_color_gamut", c"4ou", ptr::null()),
    message(c"set_auto_rotate_policy", c"5ou", ptr::null()),
    message(c"set_icc_profile_path", c"6os", ptr::null()),
    message(c"set_brightness_overrides", c"7oiii", ptr::null()),
    message(c"set_sdr_gamut_wideness", c"7ou", ptr::null()),
    message(c"set_color_profile_source", c"8ou", ptr::null()),
    message(c"set_brightness", c"9ou", ptr::null()),
    message(c"set_color_power_tradeoff", c"10ou", ptr::null()),
    message(c"set_dimming", c"11ou", ptr::null()),
    message(c"set_replication_source", c"13os", ptr::null()),
    message(c"set_ddc_ci_allowed", c"14ou", ptr::null()),
    message(c"set_max_bits_per_color", c"15ou", ptr::null()),
    message(c"set_edr_policy", c"16ou", ptr::null()),
    message(c"set_sharpness", c"17ou", ptr::null()),
    message(c"set_custom_modes", c"18oo", ptr::null()),
    message(c"set_auto_brightness", c"19ou", ptr::null()),
    message(c"set_hdr_icc_profile_path", c"20os", ptr::null()),
    message(c"set_hdr_color_profile_source", c"20ou", ptr::null()),
    message(c"set_abm_level", c"21ou", ptr::null()),
];
static CONFIG_EVENTS: [Message; 2] = [
    message(c"applied", c"", ptr::null()),
    message(c"failed", c"", ptr::null()),
];
static CONFIG: Interface = Interface {
    name: c"kde_output_configuration_v2".as_ptr(),
    version: 22,
    methods: 33,
    requests: CONFIG_REQUESTS.as_ptr(),
    events: 2,
    signals: CONFIG_EVENTS.as_ptr(),
};
static CONFIG_TYPES: Types = Types([
    &CONFIG,
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
]);
static CUSTOM_TYPES: Types = Types([
    &CUSTOM,
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
]);
static MANAGER_REQUESTS: [Message; 2] = [
    message(c"create_configuration", c"n", CONFIG_TYPES.0.as_ptr()),
    message(c"create_mode_list", c"n", CUSTOM_TYPES.0.as_ptr()),
];
static MANAGER: Interface = Interface {
    name: c"kde_output_management_v2".as_ptr(),
    version: 22,
    methods: 2,
    requests: MANAGER_REQUESTS.as_ptr(),
    events: 0,
    signals: ptr::null(),
};
#[derive(Default)]
#[allow(clippy::vec_box)] // Mode objects are retained as Wayland callback data.
struct Output {
    proxy: *mut c_void,
    name: String,
    enabled: bool,
    x: i32,
    y: i32,
    scale: f64,
    transform: i32,
    priority: u32,
    current: *mut c_void,
    modes: Vec<Box<Mode>>,
}
#[derive(Default)]
struct Mode {
    proxy: *mut c_void,
    width: i32,
    height: i32,
    refresh: i32,
    removed: bool,
}
#[derive(Default)]
#[allow(clippy::vec_box)] // Stable addresses are retained as Wayland callback data.
struct State {
    manager: *mut c_void,
    manager_version: u32,
    outputs: Vec<Box<Output>>,
    applied: Option<bool>,
}
unsafe extern "C" fn output_announced(
    _: *const c_void,
    proxy: *mut c_void,
    opcode: u32,
    _: *const c_void,
    args: *mut c_void,
) -> i32 {
    unsafe {
        let args = args.cast::<Argument>();
        if opcode == 1 {
            let s = &mut *wl_proxy_get_user_data(proxy).cast::<State>();
            let proxy = (*args).object;
            let mut output = Box::new(Output {
                proxy,
                scale: 1.0,
                ..Default::default()
            });
            wl_proxy_add_dispatcher(
                proxy,
                dispatch,
                ptr::null(),
                (&mut *output as *mut Output).cast(),
            );
            s.outputs.push(output);
        }
    }
    0
}
unsafe extern "C" fn dispatch(
    _: *const c_void,
    proxy: *mut c_void,
    opcode: u32,
    _: *const c_void,
    args: *mut c_void,
) -> i32 {
    unsafe {
        let args = args.cast::<Argument>();
        let output = &mut *wl_proxy_get_user_data(proxy).cast::<Output>();
        match opcode {
            0 => {
                output.x = (*args).integer;
                output.y = (*args.add(1)).integer;
                output.transform = (*args.add(7)).integer;
            }
            1 => output.current = (*args).object,
            2 => {
                let proxy = (*args).object;
                let mut mode = Box::new(Mode {
                    proxy,
                    ..Default::default()
                });
                wl_proxy_add_dispatcher(
                    proxy,
                    mode_event,
                    ptr::null(),
                    (&mut *mode as *mut Mode).cast(),
                );
                output.modes.push(mode);
            }
            4 => output.scale = f64::from((*args).integer) / 256.0,
            6 => output.enabled = (*args).integer != 0,
            14 => {
                output.name = CStr::from_ptr((*args).string)
                    .to_string_lossy()
                    .into_owned()
            }
            34 => output.priority = (*args).integer as u32,
            _ => {}
        }
    }
    0
}
unsafe extern "C" fn mode_event(
    _: *const c_void,
    proxy: *mut c_void,
    opcode: u32,
    _: *const c_void,
    args: *mut c_void,
) -> i32 {
    unsafe {
        let args = args.cast::<Argument>();
        let mode = &mut *wl_proxy_get_user_data(proxy).cast::<Mode>();
        match opcode {
            0 => {
                mode.width = (*args).integer;
                mode.height = (*args.add(1)).integer;
            }
            1 => mode.refresh = (*args).integer,
            3 => mode.removed = true,
            _ => {}
        }
    }
    0
}
unsafe extern "C" fn configured(
    _: *const c_void,
    proxy: *mut c_void,
    opcode: u32,
    _: *const c_void,
    _: *mut c_void,
) -> i32 {
    unsafe {
        (*wl_proxy_get_user_data(proxy).cast::<State>()).applied = Some(opcode == 0);
    }
    0
}
unsafe extern "C" fn global(
    data: *mut c_void,
    registry: *mut c_void,
    id: u32,
    name: *const c_char,
    version: u32,
) {
    unsafe {
        let s = &mut *data.cast::<State>();
        let interface = CStr::from_ptr(name);
        if interface == c"kde_output_management_v2" && version >= 3 {
            s.manager_version = version.min(22);
            s.manager = wl_proxy_marshal_flags(
                registry,
                0,
                &MANAGER,
                s.manager_version,
                0,
                id,
                MANAGER.name,
                s.manager_version,
                ptr::null::<c_void>(),
            );
        } else if interface == c"kde_output_device_registry_v2" && version >= 21 {
            let registry = wl_proxy_marshal_flags(
                registry,
                0,
                &DEVICE_REGISTRY,
                21,
                0,
                id,
                DEVICE_REGISTRY.name,
                21u32,
                ptr::null::<c_void>(),
            );
            wl_proxy_add_dispatcher(registry, output_announced, ptr::null(), data);
        } else if interface == c"kde_output_device_v2" && version >= 2 {
            let negotiated = version.min(20);
            let proxy = wl_proxy_marshal_flags(
                registry,
                0,
                &DEVICE,
                negotiated,
                0,
                id,
                DEVICE.name,
                negotiated,
                ptr::null::<c_void>(),
            );
            let mut output = Box::new(Output {
                proxy,
                scale: 1.0,
                ..Default::default()
            });
            wl_proxy_add_dispatcher(
                proxy,
                dispatch,
                ptr::null(),
                (&mut *output as *mut Output).cast(),
            );
            s.outputs.push(output);
        }
    }
}
unsafe extern "C" fn removed(_: *mut c_void, _: *mut c_void, _: u32) {}
static REGISTRY: Listeners<2> = Listeners([global as *const c_void, removed as *const c_void]);
/// Each tuple is (output name, enabled, logical position, optional scale, priority).
pub type Change = (String, bool, i32, i32, Option<f64>, u32);
struct Connection(*mut c_void);
impl Drop for Connection {
    fn drop(&mut self) {
        unsafe {
            wl_display_disconnect(self.0);
        }
    }
}
fn enumerate() -> Result<(Box<State>, Connection), String> {
    unsafe {
        let name = CString::new(wayland_socket()?).map_err(|e| e.to_string())?;
        let display = wl_display_connect(name.as_ptr());
        if display.is_null() {
            return Err("Cannot connect to KWin output management".into());
        }
        let connection = Connection(display);
        let mut s = Box::<State>::default();
        let registry = wl_proxy_marshal_flags(
            display,
            1,
            &wl_registry_interface,
            1,
            0,
            ptr::null::<c_void>(),
        );
        wl_proxy_add_listener(
            registry,
            REGISTRY.0.as_ptr(),
            (&mut *s as *mut State).cast(),
        );
        for _ in 0..3 {
            if wl_display_roundtrip(display) < 0 {
                return Err("Cannot enumerate KWin output devices".into());
            }
        }
        if s.manager.is_null() {
            return Err("KWin output management is unavailable".into());
        }
        Ok((s, connection))
    }
}
pub fn snapshot() -> Result<J, String> {
    let (s, _connection) = enumerate()?;
    Ok(J::obj([(
        "outputs",
        J::Array(
            s.outputs
                .iter()
                .map(|o| {
                    let current = o
                        .modes
                        .iter()
                        .position(|m| m.proxy == o.current)
                        .map(|i| i.to_string())
                        .unwrap_or_default();
                    J::obj([
                        ("name", o.name.clone().into()),
                        ("enabled", o.enabled.into()),
                        ("pos", J::obj([("x", o.x.into()), ("y", o.y.into())])),
                        ("scale", o.scale.into()),
                        ("priority", (o.priority as i32).into()),
                        ("rotation", (1i32 << (o.transform & 3)).into()),
                        ("transform", o.transform.into()),
                        ("currentModeId", current.into()),
                        (
                            "modes",
                            J::Array(
                                o.modes
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, m)| !m.removed)
                                    .map(|(i, m)| {
                                        J::obj([
                                            ("id", i.to_string().into()),
                                            ("refreshRate", (f64::from(m.refresh) / 1000.0).into()),
                                            (
                                                "size",
                                                J::obj([
                                                    ("width", m.width.into()),
                                                    ("height", m.height.into()),
                                                ]),
                                            ),
                                        ])
                                    })
                                    .collect(),
                            ),
                        ),
                    ])
                })
                .collect(),
        ),
    )]))
}
pub fn apply(changes: &[Change]) -> Result<(), String> {
    apply_saved(changes, None)
}
pub fn apply_saved(changes: &[Change], saved: Option<&J>) -> Result<(), String> {
    let (mut s, connection) = enumerate()?;
    let display = connection.0;
    unsafe {
        let config = wl_proxy_marshal_flags(s.manager, 0, &CONFIG, 3, 0, ptr::null::<c_void>());
        wl_proxy_add_dispatcher(
            config,
            configured,
            ptr::null(),
            (&mut *s as *mut State).cast(),
        );
        for (name, enabled, x, y, scale, priority) in changes {
            let output = s
                .outputs
                .iter()
                .find(|o| &o.name == name)
                .ok_or_else(|| format!("Output {name} is unavailable for configuration"))?;
            wl_proxy_marshal_flags(
                config,
                0,
                ptr::null(),
                3,
                0,
                output.proxy,
                i32::from(*enabled),
            );
            if *enabled {
                if let Some(old) = saved.and_then(|saved| {
                    saved["outputs"]
                        .arr()
                        .iter()
                        .find(|o| o["name"].str() == name)
                }) {
                    if let Some(old_mode) = old["modes"]
                        .arr()
                        .iter()
                        .find(|m| m["id"].str() == old["currentModeId"].str())
                    {
                        if let Some(mode) = output.modes.iter().find(|m| {
                            !m.removed
                                && i64::from(m.width) == old_mode["size"]["width"].int()
                                && i64::from(m.height) == old_mode["size"]["height"].int()
                                && (f64::from(m.refresh) / 1000.0 - old_mode["refreshRate"].num())
                                    .abs()
                                    < 0.2
                        }) {
                            wl_proxy_marshal_flags(
                                config,
                                1,
                                ptr::null(),
                                3,
                                0,
                                output.proxy,
                                mode.proxy,
                            );
                        }
                    }
                    let transform = if old.has("transform") {
                        old["transform"].int() as i32
                    } else {
                        match old["rotation"].int() {
                            2 => 1,
                            4 => 2,
                            8 => 3,
                            _ => 0,
                        }
                    };
                    wl_proxy_marshal_flags(config, 2, ptr::null(), 3, 0, output.proxy, transform);
                }
                wl_proxy_marshal_flags(config, 3, ptr::null(), 3, 0, output.proxy, *x, *y);
                if let Some(scale) = scale {
                    if !(0.5..=4.0).contains(scale) {
                        return Err("Invalid output scale".into());
                    }
                    wl_proxy_marshal_flags(
                        config,
                        4,
                        ptr::null(),
                        3,
                        0,
                        output.proxy,
                        (scale * 256.0).round() as i32,
                    );
                }
                if *priority > 0 {
                    wl_proxy_marshal_flags(config, 11, ptr::null(), 3, 0, output.proxy, *priority);
                }
            }
        }
        wl_proxy_marshal_flags(config, 5, ptr::null(), 3, 0);
        for _ in 0..4 {
            if wl_display_roundtrip(display) < 0 {
                return Err("KWin output configuration connection failed".into());
            }
            if let Some(ok) = s.applied {
                return if ok {
                    Ok(())
                } else {
                    Err("KWin rejected the output configuration".into())
                };
            }
        }
        Err("KWin did not confirm the output configuration".into())
    }
}

static CUSTOM_REQUESTS: [Message; 6] = [
    message(c"destroy", c"", ptr::null()),
    message(c"add_mode", c"", ptr::null()),
    message(c"set_resolution", c"uu", ptr::null()),
    message(c"set_refresh_rate", c"u", ptr::null()),
    message(c"set_reduced_blanking", c"u", ptr::null()),
    message(c"add_cvt", c"22uuuuuuuuuuuu", ptr::null()),
];
static CUSTOM: Interface = Interface {
    name: c"kde_mode_list_v2".as_ptr(),
    version: 22,
    methods: 6,
    requests: CUSTOM_REQUESTS.as_ptr(),
    events: 0,
    signals: ptr::null(),
};
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> i32;
    fn free(data: *mut c_void);
}
fn client_refresh_modes(maximum: f64) -> Vec<f64> {
    let mut rates = vec![30.0, 60.0, 75.0, 90.0, 120.0, 144.0, 165.0];
    // Prefer the client's exact cadence when it is close to a standard one.
    // Keeping the first sorted entry used to discard 60.049 in favor of 60.
    rates.retain(|rate| *rate < maximum && maximum - *rate >= 0.1);
    rates.push(maximum);
    rates
}

/// Only session-created virtual outputs may receive client modes. Physical
/// monitors are never reprogrammed. A later user-selected mode is left intact.
pub fn refresh_rates(requests: &[(String, u32, u32, f64)]) -> Result<(), String> {
    if requests.is_empty()
        || requests.len() > 16
        || requests.iter().any(|(name, w, h, rate)| {
            !name.starts_with("Virtual-FNRDP-") && !name.starts_with("FNRDP-")
                || !(200..=8192).contains(w)
                || !(200..=8192).contains(h)
                || !rate.is_finite()
                || !(24.0..=1000.0).contains(rate)
        })
    {
        return Err("Invalid remote refresh-rate request".into());
    }
    let (mut s, connection) = enumerate()?;
    if s.manager_version < 22 {
        return Err("The compositor does not support custom refresh modes".into());
    }
    unsafe {
        let library = dlopen(c"libxcvt.so.0".as_ptr(), 2);
        if library.is_null() {
            return Err("The system display timing library is unavailable".into());
        }
        let symbol = dlsym(library, c"libxcvt_gen_mode_info".as_ptr());
        if symbol.is_null() {
            dlclose(library);
            return Err("Display timing generation is unavailable".into());
        }
        let generate: unsafe extern "C" fn(
            i32,
            i32,
            f32,
            bool,
            bool,
        ) -> *mut crate::rdp::abi::HostCvtMode = std::mem::transmute(symbol);
        let config = wl_proxy_marshal_flags(s.manager, 0, &CONFIG, 22, 0, ptr::null::<c_void>());
        wl_proxy_add_dispatcher(
            config,
            configured,
            ptr::null(),
            (&mut *s as *mut State).cast(),
        );
        for (name, width, height, rate) in requests {
            let Some(output) = s.outputs.iter().find(|o| &o.name == name) else {
                continue;
            };
            let list = wl_proxy_marshal_flags(s.manager, 1, &CUSTOM, 22, 0, ptr::null::<c_void>());
            // Offer standard lower cadences too, so KDE Display Settings can
            // change the remote display without recreating the RDP session.
            for hz in client_refresh_modes(*rate) {
                let mode = generate(*width as i32, *height as i32, hz as f32, true, false);
                if mode.is_null() {
                    continue;
                }
                let m = &*mode;
                // libxcvt's sync flag bits match DRM for these progressive modes.
                wl_proxy_marshal_flags(
                    list,
                    5,
                    ptr::null(),
                    22,
                    0,
                    (hz * f64::from(m.htotal) * f64::from(m.vtotal) / 1000.0).floor() as u32,
                    m.hdisplay,
                    u32::from(m.hsync_start),
                    u32::from(m.hsync_end),
                    u32::from(m.htotal),
                    0u32,
                    m.vdisplay,
                    u32::from(m.vsync_start),
                    u32::from(m.vsync_end),
                    u32::from(m.vtotal),
                    0u32,
                    m.mode_flags,
                );
                free(mode.cast());
            }
            wl_proxy_marshal_flags(config, 28, ptr::null(), 22, 0, output.proxy, list);
            wl_proxy_marshal_flags(list, 0, ptr::null(), 22, 1);
        }
        dlclose(library);
        wl_proxy_marshal_flags(config, 5, ptr::null(), 22, 0);
        for _ in 0..3 {
            if s.applied.is_some() || wl_display_roundtrip(connection.0) < 0 {
                break;
            }
        }
        wl_proxy_marshal_flags(config, 6, ptr::null(), 22, 1);
        if s.applied != Some(true) {
            return Err("The compositor rejected remote refresh modes".into());
        }
    }
    // Mode objects only become available after the first configuration applies.
    let (mut s, connection) = enumerate()?;
    unsafe {
        let config = wl_proxy_marshal_flags(s.manager, 0, &CONFIG, 22, 0, ptr::null::<c_void>());
        wl_proxy_add_dispatcher(
            config,
            configured,
            ptr::null(),
            (&mut *s as *mut State).cast(),
        );
        for (name, width, height, hz) in requests {
            if let Some(output) = s.outputs.iter().find(|o| &o.name == name) {
                if let Some(mode) = output
                    .modes
                    .iter()
                    .filter(|m| {
                        !m.removed && m.width == *width as i32 && m.height == *height as i32
                    })
                    .min_by(|a, b| {
                        (f64::from(a.refresh) - hz * 1000.0)
                            .abs()
                            .total_cmp(&(f64::from(b.refresh) - hz * 1000.0).abs())
                    })
                {
                    wl_proxy_marshal_flags(config, 1, ptr::null(), 22, 0, output.proxy, mode.proxy);
                }
            }
        }
        wl_proxy_marshal_flags(config, 5, ptr::null(), 22, 0);
        for _ in 0..3 {
            if s.applied.is_some() || wl_display_roundtrip(connection.0) < 0 {
                break;
            }
        }
        wl_proxy_marshal_flags(config, 6, ptr::null(), 22, 1);
        if s.applied != Some(true) {
            return Err("The compositor rejected the selected remote refresh rate".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::client_refresh_modes;
    #[test]
    fn exact_client_cadence_wins_over_nearby_standard_modes() {
        for maximum in [59.94, 60.0, 60.04899978637695, 74.97, 119.88, 169.831] {
            let rates = client_refresh_modes(maximum);
            assert_eq!(rates.last(), Some(&maximum));
            assert!(rates.iter().all(|rate| *rate <= maximum));
            assert!(rates.windows(2).all(|pair| pair[1] - pair[0] >= 0.1));
        }
        assert_eq!(client_refresh_modes(60.04899978637695), vec![30.0, 60.04899978637695]);
        assert_eq!(client_refresh_modes(59.94), vec![30.0, 59.94]);
        assert_eq!(client_refresh_modes(24.0), vec![24.0]);
    }
}
