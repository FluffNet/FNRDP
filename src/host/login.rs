//! Isolated TLS sign-in screen. Rust receives passwords; QML only receives
//! plaintext while the user explicitly reveals it. No desktop starts before PAM.
use crate::{crypto::Secret, json::J, rdp::Image, storage};
use std::{
    ffi::{CStr, CString, c_char, c_void},
    fs,
    path::PathBuf,
    process::{Child, Command, Stdio},
    ptr,
    time::{Duration, Instant},
};
#[repr(C)]
struct Names {
    rules: *const c_char,
    model: *const c_char,
    layout: *const c_char,
    variant: *const c_char,
    options: *const c_char,
}
#[link(name = "xkbcommon")]
unsafe extern "C" {
    fn xkb_context_new(flags: u32) -> *mut c_void;
    fn xkb_context_unref(context: *mut c_void);
    fn xkb_keymap_new_from_names(
        context: *mut c_void,
        names: *const Names,
        flags: u32,
    ) -> *mut c_void;
    fn xkb_keymap_unref(keymap: *mut c_void);
    fn xkb_state_new(keymap: *mut c_void) -> *mut c_void;
    fn xkb_state_unref(state: *mut c_void);
    fn xkb_state_update_key(state: *mut c_void, key: u32, direction: u32) -> u32;
    fn xkb_keymap_mod_get_index(keymap: *mut c_void, name: *const c_char) -> u32;
    fn xkb_state_serialize_mods(state: *mut c_void, components: u32) -> u32;
    fn xkb_state_update_mask(
        state: *mut c_void,
        depressed: u32,
        latched: u32,
        locked: u32,
        layout_depressed: u32,
        layout_latched: u32,
        layout_locked: u32,
    ) -> u32;
    fn xkb_state_key_get_utf8(
        state: *mut c_void,
        key: u32,
        buffer: *mut c_char,
        size: usize,
    ) -> i32;
}
struct Keyboard {
    state: *mut c_void,
    caps: u32,
    num: u32,
    control: u32,
    shift: u32,
}
impl Keyboard {
    fn new(layout: &str) -> Result<Self, String> {
        unsafe {
            let layout = CString::new(layout).unwrap();
            let context = xkb_context_new(0);
            if context.is_null() {
                return Err("Cannot initialize sign-in keyboard".into());
            }
            let names = Names {
                rules: ptr::null(),
                model: ptr::null(),
                layout: layout.as_ptr(),
                variant: ptr::null(),
                options: ptr::null(),
            };
            let keymap = xkb_keymap_new_from_names(context, &names, 0);
            xkb_context_unref(context);
            if keymap.is_null() {
                return Err("Cannot initialize sign-in keyboard layout".into());
            }
            let state = xkb_state_new(keymap);
            let modifier = |name: &CStr| {
                1u32.checked_shl(xkb_keymap_mod_get_index(keymap, name.as_ptr()))
                    .unwrap_or(0)
            };
            let (caps, num, control, shift) = (modifier(c"Lock"), modifier(c"Mod2"), modifier(c"Control"), modifier(c"Shift"));
            xkb_keymap_unref(keymap);
            if state.is_null() {
                return Err("Cannot initialize sign-in keyboard state".into());
            }
            Ok(Self { state, caps, num, control, shift })
        }
    }
    fn shift_down(&self) -> bool {
        unsafe { xkb_state_serialize_mods(self.state, 8) & self.shift != 0 }
    }
    fn control_down(&self) -> bool {
        unsafe { xkb_state_serialize_mods(self.state, 8) & self.control != 0 }
    }
    fn synchronize(&mut self, flags: u32) {
        unsafe {
            let locked = (xkb_state_serialize_mods(self.state, 4) & !(self.caps | self.num))
                | if flags & 4 != 0 { self.caps } else { 0 }
                | if flags & 2 != 0 { self.num } else { 0 };
            xkb_state_update_mask(
                self.state,
                xkb_state_serialize_mods(self.state, 1),
                xkb_state_serialize_mods(self.state, 2),
                locked,
                0,
                0,
                0,
            );
        }
    }
    fn key(&mut self, code: u32, down: bool) -> String {
        unsafe {
            xkb_state_update_key(self.state, code + 8, u32::from(down));
            if !down {
                return String::new();
            }
            let mut text = [0u8; 128];
            let n =
                xkb_state_key_get_utf8(self.state, code + 8, text.as_mut_ptr().cast(), text.len());
            if n > 0 && (n as usize) < text.len() {
                String::from_utf8_lossy(&text[..n as usize]).into_owned()
            } else {
                String::new()
            }
        }
    }
}
impl Drop for Keyboard {
    fn drop(&mut self) {
        unsafe {
            xkb_state_unref(self.state);
        }
    }
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
enum Focus { #[default] Password, Reveal, Submit }
impl Focus {
    fn next(self, reverse: bool) -> Self {
        match (self, reverse) {
            (Self::Password, false) | (Self::Submit, true) => Self::Reveal,
            (Self::Reveal, false) | (Self::Password, true) => Self::Submit,
            _ => Self::Password,
        }
    }
    fn name(self) -> &'static str {
        match self { Self::Password => "password", Self::Reveal => "reveal", Self::Submit => "submit" }
    }
}
pub struct Screen {
    child: Child,
    root: PathBuf,
    user: String,
    pub started: Instant,
    keyboard: Keyboard,
    secret: Secret,
    unicode: super::input::Unicode,
    seq: u64,
    frame_seq: i64,
    pixels: Vec<u8>,
    submitted: bool,
    error: bool,
    attempts: u32,
    submit: Option<[i64; 4]>,
    reveal_button: Option<[i64; 4]>,
    password_field: Option<[i64; 4]>,
    focus: Focus,
    revealed: bool,
    selected: bool,
    pub width: u32,
    pub height: u32,
    region: J,
}
pub fn primary_region(monitors: &[crate::rdp::abi::Monitor], width: u32, height: u32) -> J {
    let left = monitors.iter().map(|m| m.x).min().unwrap_or(0);
    let top = monitors.iter().map(|m| m.y).min().unwrap_or(0);
    let primary = monitors
        .iter()
        .find(|m| m.is_primary != 0)
        .or_else(|| monitors.first());
    let (x, y, w, h, scale) = primary
        .and_then(|m| {
            let x = i64::from(m.x) - i64::from(left);
            let y = i64::from(m.y) - i64::from(top);
            (m.width > 0
                && m.height > 0
                && x >= 0
                && y >= 0
                && x + i64::from(m.width) <= i64::from(width)
                && y + i64::from(m.height) <= i64::from(height))
            .then_some((
                x,
                y,
                m.width as u32,
                m.height as u32,
                if (100..=500).contains(&m.attributes.desktopScaleFactor) {
                    f64::from(m.attributes.desktopScaleFactor) / 100.0
                } else {
                    1.0
                },
            ))
        })
        .unwrap_or((0, 0, width, height, 1.0));
    J::obj([
        ("x", x.into()),
        ("y", y.into()),
        ("width", (w as i64).into()),
        ("height", (h as i64).into()),
        ("scale", J::Number(scale)),
    ])
}
fn layout(id: u32) -> (&'static str, &'static str) {
    match id & 0xffff {
        0x0809 => ("gb", "English (UK)"),
        0x0407 => ("de", "German"),
        0x040c => ("fr", "French"),
        0x040a | 0x0c0a => ("es", "Spanish"),
        0x0410 => ("it", "Italian"),
        0x0419 => ("ru", "Russian"),
        0x040d => ("il", "Hebrew"),
        0x0416 => ("br", "Portuguese (Brazil)"),
        0x0816 => ("pt", "Portuguese"),
        0x0415 => ("pl", "Polish"),
        _ => ("us", "English (US)"),
    }
}
impl Screen {
    pub fn new(
        user: &str,
        width: u32,
        height: u32,
        keyboard_layout: u32,
        region: J,
    ) -> Result<Self, String> {
        let runtime =
            std::env::var("FNRDP_HOST_RUNTIME").map_err(|_| "Missing private host runtime")?;
        let root = PathBuf::from(runtime).join(format!(
            "signin-{}",
            crate::crypto::hex(&crate::crypto::random::<8>()?)
        ));
        fs::create_dir(&root).map_err(|e| e.to_string())?;
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
        // KDE's control style writes application settings even when rendering
        // offscreen. Keep those writes in this private, disposable runtime;
        // the host deliberately mounts the user's home read-only.
        let config = root.join("config");
        fs::create_dir(&config).map_err(|e| e.to_string())?;
        fs::set_permissions(&config, fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
        let user_config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
        if let Some(source) = user_config {
            if let Ok(theme) = storage::read(&source.join("kdeglobals"), 1024 * 1024) {
                storage::atomic_write(&config.join("kdeglobals"), &theme, true)?;
            }
        }
        let (keyboard_layout, keyboard_name) = layout(keyboard_layout);
        let child = Command::new(
            std::env::var_os("FNRDP_LOGIN_APP").unwrap_or_else(|| "/usr/bin/fnrdp".into()),
        )
        .args([
            "--host-login-ui",
            root.to_str().ok_or("Invalid runtime")?,
            &width.to_string(),
            &height.to_string(),
        ])
        .env("QT_QPA_PLATFORM", "offscreen")
        .env("QT_QUICK_BACKEND", "software")
        .env("QT_SCALE_FACTOR", "1")
        .env("XDG_CONFIG_HOME", &config)
        .env("FNRDP_LOGIN_KEYBOARD", keyboard_name)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
        let mut screen = Self {
            child,
            root,
            user: user.into(),
            started: Instant::now(),
            keyboard: Keyboard::new(keyboard_layout)?,
            secret: Secret(Vec::with_capacity(4096)),
            unicode: Default::default(),
            seq: 0,
            frame_seq: -1,
            pixels: Vec::new(),
            submitted: false,
            error: false,
            attempts: 0,
            submit: None,
            reveal_button: None,
            password_field: None,
            focus: Focus::Password,
            revealed: false,
            selected: false,
            width,
            height,
            region,
        };
        screen.publish()?;
        Ok(screen)
    }
    fn publish(&mut self) -> Result<(), String> {
        self.seq += 1;
        let length = std::str::from_utf8(&self.secret.0)
            .map(|s| s.chars().count())
            .unwrap_or(0);
        let mut value = J::obj([
            ("seq", (self.seq as i64).into()),
            ("partialFrames", true.into()),
            ("user", self.user.clone().into()),
            ("length", (length as i64).into()),
            ("revealed", self.revealed.into()),
            ("selected", self.selected.into()),
            ("focus", self.focus.name().into()),
            (
                "password",
                if self.revealed {
                    std::str::from_utf8(&self.secret.0).unwrap_or("")
                } else {
                    ""
                }
                .into(),
            ),
            ("error", self.error.into()),
            ("region", self.region.clone()),
        ]);
        let encoded = Secret(value.encode().into_bytes());
        if let J::Object(fields) = &mut value {
            if let Some(J::String(text)) = fields.get_mut("password") {
                // The explicit preview also lives briefly in the private RAM
                // runtime file. Erase temporary Rust serialization buffers.
                unsafe {
                    crate::crypto::erase(text.as_bytes_mut());
                }
            }
        }
        storage::atomic_write(&self.root.join("state.json"), &encoded.0, true)
    }
    fn text(&mut self, text: &str) {
        let retained = if self.selected { 0 } else { self.secret.0.len() };
        if !text.is_empty() && !text.chars().any(char::is_control) && retained + text.len() <= 4096 {
            if self.selected { self.clear(); }
            self.secret.0.extend_from_slice(text.as_bytes());
            let _ = self.publish();
        }
    }
    fn clear(&mut self) {
        crate::crypto::erase(&mut self.secret.0);
        self.secret.0.clear();
        self.selected = false;
    }
    fn select_all(&mut self) {
        self.selected = !self.secret.0.is_empty();
        let _ = self.publish();
    }
    fn tab(&mut self) {
        self.focus = self.focus.next(self.keyboard.shift_down());
        self.selected = false;
        let _ = self.publish();
    }
    fn activate(&mut self) {
        if self.focus == Focus::Reveal {
            self.revealed = !self.revealed;
            let _ = self.publish();
        } else {
            self.submitted = !self.secret.0.is_empty();
        }
    }
    pub fn key(&mut self, flags: u16, scan: u8) {
        let Some(code) = super::input::scan_code(scan, flags) else {
            return;
        };
        let down = flags & 0x8000 == 0;
        let text = self.keyboard.key(code, down);
        if !down {
            return;
        }
        if code == 15 && !self.keyboard.control_down() {
            self.tab();
            return;
        }
        if self.focus != Focus::Password && code != 1 {
            if matches!(code, 28 | 96 | 57) { self.activate(); }
            return;
        }
        if self.keyboard.control_down() && text == "\u{1}" {
            self.select_all();
            return;
        }
        match code {
            28 | 96 => self.activate(),
            14 | 111 if self.selected => {
                self.clear();
                let _ = self.publish();
            }
            14 => {
                if let Ok(value) = std::str::from_utf8(&self.secret.0) {
                    if let Some((at, _)) = value.char_indices().next_back() {
                        crate::crypto::erase(&mut self.secret.0[at..]);
                        self.secret.0.truncate(at);
                    }
                }
                let _ = self.publish();
            }
            1 => {
                self.focus = Focus::Password;
                self.revealed = false;
                self.clear();
                let _ = self.publish();
            }
            _ => self.text(&text),
        }
    }
    pub fn unicode(&mut self, flags: u16, unit: u16) {
        if let Some(code) = self.unicode.decode(unit, flags & 0x8000 == 0) {
            if flags & 0x8000 == 0 {
                if let Some(c) = char::from_u32(code) {
                    if c == '\t' && !self.keyboard.control_down() {
                        self.tab();
                        return;
                    }
                    if self.focus != Focus::Password {
                        if matches!(c, '\r' | '\n' | ' ') { self.activate(); }
                        return;
                    }
                    if self.keyboard.control_down() && matches!(c, '\u{1}' | 'a' | 'A') {
                        self.select_all();
                    } else {
                        self.text(&c.to_string());
                    }
                }
            }
        }
    }
    pub fn synchronize(&mut self, flags: u32) {
        self.keyboard.synchronize(flags);
    }
    pub fn click(&mut self, flags: u16, x: u16, y: u16) {
        if flags & 0x9000 == 0x9000 && contains(self.reveal_button, x, y) {
            self.revealed = !self.revealed;
            let _ = self.publish();
            return;
        }
        if flags & 0x9000 == 0x9000 && contains(self.password_field, x, y) {
            self.focus = Focus::Password;
            let _ = self.publish();
        } else if flags & 0x9000 == 0x9000 && contains(self.submit, x, y) {
            self.focus = Focus::Submit;
            self.activate();
            let _ = self.publish();
        }
    }
    pub fn submission(&mut self) -> Option<Secret> {
        if !self.submitted {
            return None;
        }
        self.submitted = false;
        self.focus = Focus::Password;
        self.revealed = false;
        self.selected = false;
        self.attempts += 1;
        let secret = std::mem::replace(&mut self.secret, Secret(Vec::with_capacity(4096)));
        let _ = self.publish();
        Some(secret)
    }
    pub fn rejected(&mut self) {
        self.error = true;
        self.focus = Focus::Password;
        self.revealed = false;
        let _ = self.publish();
    }
    pub fn alive(&mut self) -> bool {
        self.started.elapsed() < Duration::from_secs(180)
            && self.attempts < 5
            && self.child.try_wait().is_ok_and(|s| s.is_none())
    }
    pub fn frame(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        let bytes = storage::read(&self.root.join("frame.json"), 1024).ok()?;
        let value = J::parse(&bytes).ok()?;
        let seq = value["seq"].int();
        if seq == self.frame_seq {
            return None;
        }
        let bytes = storage::read(&self.root.join("frame.png"), 64 * 1024 * 1024).ok()?;
        let image = Image::decode(&bytes, 1);
        let area = &value["frame"];
        // First frame is complete. Later frames may replace a bounded region,
        // including the previous card position after a layout/error change.
        let (x, y, width, height) = if area["width"].int() > 0 {
            (area["x"].int(), area["y"].int(), area["width"].int(), area["height"].int())
        } else { (0, 0, i64::from(self.width), i64::from(self.height)) };
        if !apply_frame(&mut self.pixels, self.width, self.height,
            [x, y, width, height], &image) { return None; }
        let bounds = |button: &J| {
            let bounds = [
                button["x"].int(),
                button["y"].int(),
                button["width"].int(),
                button["height"].int(),
            ];
            (bounds[0] >= 0
                && bounds[1] >= 0
                && bounds[2] > 0
                && bounds[3] > 0
                && bounds[2] <= i64::from(self.width)
                && bounds[3] <= i64::from(self.height)
                && bounds[0] <= i64::from(self.width) - bounds[2]
                && bounds[1] <= i64::from(self.height) - bounds[3])
                .then_some(bounds)
        };
        self.submit = bounds(&value["submit"]);
        self.reveal_button = bounds(&value["reveal"]);
        self.password_field = bounds(&value["passwordField"]);
        // Acknowledge only after decoding/composition. The renderer retains
        // one pending image and coalesces newer edits until it is consumed.
        storage::atomic_write(&self.root.join("consumed.json"),
            J::obj([("seq", seq.into())]).encode().as_bytes(), true).ok()?;
        self.frame_seq = seq;
        Some((self.width, self.height, self.pixels.clone()))
    }
}
fn apply_frame(pixels: &mut Vec<u8>, width: u32, height: u32, area: [i64; 4], image: &Image) -> bool {
    let [x, y, w, h] = area;
    let full = x == 0 && y == 0 && w == i64::from(width) && h == i64::from(height);
    let Some(size) = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4)) else { return false; };
    if x < 0 || y < 0 || w <= 0 || h <= 0 || w > i64::from(width) || h > i64::from(height)
        || x > i64::from(width) - w || y > i64::from(height) - h
        || (i64::from(image.width), i64::from(image.height)) != (w, h)
        || image.pixels.len() != (w as usize) * (h as usize) * 4
        || (!full && pixels.len() != size) { return false; }
    if full {
        pixels.clear();
        pixels.extend_from_slice(&image.pixels);
    } else {
        let stride = width as usize * 4;
        let row = w as usize * 4;
        for line in 0..h as usize {
            let offset = (y as usize + line) * stride + x as usize * 4;
            pixels[offset..offset + row].copy_from_slice(&image.pixels[line * row..(line + 1) * row]);
        }
    }
    true
}
fn contains(bounds: Option<[i64; 4]>, x: u16, y: u16) -> bool {
    bounds.is_some_and(|[left, top, width, height]| {
        (left..left + width).contains(&i64::from(x)) && (top..top + height).contains(&i64::from(y))
    })
}
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sign_in_focus_wraps_in_both_directions() {
        let mut focus = Focus::Password;
        for expected in [Focus::Reveal, Focus::Submit, Focus::Password] {
            focus = focus.next(false);
            assert_eq!(focus, expected);
        }
        for expected in [Focus::Submit, Focus::Reveal, Focus::Password] {
            focus = focus.next(true);
            assert_eq!(focus, expected);
        }
    }
    #[test]
    fn sign_in_frame_patches_preserve_pixels_and_reject_invalid_regions() {
        let mut pixels = Vec::new();
        let patch = Image { width: 1, height: 1, pixels: vec![9; 4] };
        assert!(!apply_frame(&mut pixels, 3, 2, [1, 0, 1, 1], &patch));
        let full = Image { width: 3, height: 2, pixels: vec![1; 24] };
        assert!(apply_frame(&mut pixels, 3, 2, [0, 0, 3, 2], &full));
        assert!(apply_frame(&mut pixels, 3, 2, [1, 1, 1, 1], &patch));
        assert_eq!(&pixels[16..20], &[9; 4]);
        assert_eq!(&pixels[..16], &[1; 16]);
        assert_eq!(&pixels[20..], &[1; 4]);
        let expected = pixels.clone();
        for area in [[-1, 0, 1, 1], [3, 0, 1, 1], [0, 2, 1, 1],
            [0, 0, i64::MAX, 1], [0, 0, 2, 1], [0, 0, 0, 1]] {
            assert!(!apply_frame(&mut pixels, 3, 2, area, &patch));
            assert_eq!(pixels, expected);
        }
    }
    #[test]
    fn sign_in_uses_primary_monitor_with_negative_origin_and_portrait_layout() {
        let mut monitors: [crate::rdp::abi::Monitor; 2] = crate::rdp::abi::zero();
        monitors[0].x = -1920;
        monitors[0].width = 1920;
        monitors[0].height = 1080;
        monitors[1].width = 1440;
        monitors[1].height = 2560;
        monitors[1].is_primary = 1;
        monitors[1].attributes.desktopScaleFactor = 125;
        let region = primary_region(&monitors, 3360, 2560);
        assert_eq!(region["x"].int(), 1920);
        assert_eq!(region["width"].int(), 1440);
        assert_eq!(region["height"].int(), 2560);
        assert_eq!(region["scale"].num(), 1.25);
        monitors[1].width = i32::MAX;
        assert_eq!(primary_region(&monitors, 3360, 2560)["width"].int(), 3360);
    }
    #[test]
    fn password_keyboard_respects_shift_release_and_french_layout() {
        let mut us = Keyboard::new("us").unwrap();
        assert_eq!(us.key(30, true), "a");
        assert_eq!(us.key(30, false), "");
        us.key(42, true);
        assert_eq!(us.key(2, true), "!");
        us.key(2, false);
        us.key(42, false);
        assert_eq!(us.key(2, true), "1");
        let mut fr = Keyboard::new(layout(0x040c).0).unwrap();
        assert_eq!(fr.key(16, true), "a");
    }
    #[test]
    fn select_all_keyboard_uses_control_state_and_layout() {
        for (layout, a) in [("us", 30), ("fr", 16)] {
            let mut keyboard = Keyboard::new(layout).unwrap();
            assert!(!keyboard.control_down());
            keyboard.key(29, true);
            assert!(keyboard.control_down());
            assert_eq!(keyboard.key(a, true), "\u{1}");
            keyboard.key(a, false);
            keyboard.key(29, false);
            assert!(!keyboard.control_down());
            assert_eq!(keyboard.key(a, true), "a");
        }
    }
    #[test]
    fn sign_in_honors_client_numlock_and_capslock() {
        for layout in ["us", "il"] {
            let mut keyboard = Keyboard::new(layout).unwrap();
            keyboard.synchronize(2);
            let mut digits = String::new();
            for code in [71, 82, 72, 73, 80] {
                digits.push_str(&keyboard.key(code, true));
                keyboard.key(code, false);
            }
            assert_eq!(digits, "70892");
            keyboard.synchronize(0);
            assert_ne!(keyboard.key(82, true), "0");
        }
        let mut keyboard = Keyboard::new("us").unwrap();
        keyboard.synchronize(4);
        assert_eq!(keyboard.key(30, true), "A");
        keyboard.key(30, false);
        keyboard.synchronize(0);
        assert_eq!(keyboard.key(30, true), "a");
    }

    #[test]
    #[ignore = "Requires the isolated real sign-in renderer; measures input-to-frame latency"]
    fn real_sign_in_input_latency() {
        let (width, height) = if std::env::var_os("FNRDP_LOGIN_BENCH_4K").is_some() {
            (3840, 2160)
        } else { (1280, 720) };
        let mut screen = Screen::new("latency test", width, height, 0x0409,
            primary_region(&[], width, height)).unwrap();
        fn wait(screen: &mut Screen) {
            let start = Instant::now();
            loop {
                if screen.frame().is_some() && screen.frame_seq == screen.seq as i64 { return; }
                assert!(start.elapsed() < Duration::from_secs(12), "render timed out");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        wait(&mut screen);
        let mut timings = Vec::new();
        for _ in 0..24 {
            // Vary the phase relative to the old 50ms polling timer.
            std::thread::sleep(Duration::from_millis(7));
            let start = Instant::now();
            screen.text("x");
            wait(&mut screen);
            timings.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        timings.sort_by(f64::total_cmp);
        println!("SIGNIN_LATENCY {width}x{height} samples={} median_ms={:.2} p95_ms={:.2} max_ms={:.2}",
            timings.len(), timings[12], timings[22], timings[23]);
        for _ in 0..100 { screen.text("x"); }
        wait(&mut screen);
        assert_eq!(screen.frame_seq, screen.seq as i64, "burst must reach latest state");
        let seq = screen.frame_seq;
        std::thread::sleep(Duration::from_millis(150));
        assert!(screen.frame().is_none(), "idle sign-in must not produce extra frames");
        assert_eq!(screen.frame_seq, seq);
    }
    #[test]
    #[ignore = "Requires FNRDP_LOGIN_APP and a private FNRDP_HOST_RUNTIME for the real offscreen Qt screen"]
    fn real_sign_in_eye_hides_on_submit_rejection_and_escape() {
        fn wait(screen: &mut Screen) {
            let started = Instant::now();
            loop {
                if screen.frame().is_some()
                    && screen.frame_seq == screen.seq as i64
                    && screen.reveal_button.is_some()
                {
                    break;
                }
                assert!(
                    started.elapsed() < Duration::from_secs(12),
                    "Sign-in render timed out"
                );
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        fn read(screen: &Screen) -> J {
            J::parse(&storage::read(&screen.root.join("state.json"), 16384).unwrap()).unwrap()
        }
        fn toggle(screen: &mut Screen) {
            let [x, y, w, h] = screen.reveal_button.unwrap();
            screen.click(0x9000, (x + w / 2) as u16, (y + h / 2) as u16);
        }
        let mut screen = Screen::new(
            "test account",
            1280,
            720,
            0x0409,
            primary_region(&[], 1280, 720),
        )
        .unwrap();
        wait(&mut screen);
        fn press(screen: &mut Screen, scan: u8) {
            screen.key(0, scan);
            screen.key(0x8000, scan);
        }
        press(&mut screen, 0x0f);
        assert_eq!(read(&screen)["focus"].str(), "reveal");
        press(&mut screen, 0x1e);
        screen.unicode(0, 'x' as u16);
        assert!(screen.secret.0.is_empty(), "button focus must not edit the password");
        press(&mut screen, 0x1c);
        assert!(screen.revealed);
        assert!(screen.submission().is_none());
        press(&mut screen, 0x39);
        assert!(!screen.revealed);
        wait(&mut screen);
        if let Some(photo) = std::env::var_os("FNRDP_LOGIN_FOCUS_PHOTO") {
            fs::write(photo, Image { width: screen.width as i32, height: screen.height as i32,
                pixels: screen.pixels.clone() }.encode(1)).unwrap();
        }
        screen.key(0, 0x2a);
        press(&mut screen, 0x0f);
        assert_eq!(screen.focus, Focus::Password);
        press(&mut screen, 0x0f);
        assert_eq!(screen.focus, Focus::Submit);
        screen.key(0x8000, 0x2a);
        press(&mut screen, 0x0f);
        assert_eq!(screen.focus, Focus::Password);
        screen.text("focus-test");
        press(&mut screen, 0x0f);
        press(&mut screen, 0x0f);
        assert_eq!(screen.focus, Focus::Submit);
        press(&mut screen, 0x1c);
        assert_eq!(screen.submission().unwrap().0, b"focus-test");
        assert_eq!(screen.focus, Focus::Password);
        press(&mut screen, 0x0f);
        wait(&mut screen);
        let [x, y, _, h] = screen.password_field.unwrap();
        screen.click(0x9000, (x + 8) as u16, (y + h / 2) as u16);
        assert_eq!(screen.focus, Focus::Password);
        screen.text("preview-test");
        assert_eq!(read(&screen)["password"].str(), "");
        toggle(&mut screen);
        assert_eq!(read(&screen)["password"].str(), "preview-test");
        wait(&mut screen);
        toggle(&mut screen);
        assert_eq!(read(&screen)["password"].str(), "");
        wait(&mut screen);
        if let Some(photo) = std::env::var_os("FNRDP_LOGIN_TEST_PHOTO") {
            fs::write(photo, Image { width: screen.width as i32, height: screen.height as i32,
                pixels: screen.pixels.clone() }.encode(1)).unwrap();
        }
        toggle(&mut screen);
        screen.key(0, 0x1c);
        let secret = screen.submission().unwrap();
        assert_eq!(&secret.0, b"preview-test");
        assert!(!read(&screen)["revealed"].bool());
        assert_eq!(read(&screen)["password"].str(), "");
        screen.rejected();
        assert!(read(&screen)["error"].bool());
        screen.text("another-test");
        toggle(&mut screen);
        screen.key(0, 1);
        assert_eq!(read(&screen)["length"].int(), 0);
        assert!(!read(&screen)["revealed"].bool());
        assert_eq!(read(&screen)["password"].str(), "");

        // Left/right Control, Unicode input, replacement and both deletion keys
        // exercise the real Rust input path and offscreen QML renderer.
        for control_flags in [0, 0x100] {
            for deletion in [(0, 0x0e), (0x100, 0x53)] {
                screen.text("old-סיסמה");
                screen.key(control_flags, 0x1d);
                screen.key(0, 0x1e);
                screen.key(0x8000, 0x1e);
                screen.key(control_flags | 0x8000, 0x1d);
                assert!(read(&screen)["selected"].bool());
                assert_eq!(read(&screen)["password"].str(), "");
                wait(&mut screen);
                if let Some(photo) = std::env::var_os("FNRDP_LOGIN_SELECTION_PHOTO") {
                    fs::write(photo, Image { width: screen.width as i32, height: screen.height as i32,
                pixels: screen.pixels.clone() }.encode(1)).unwrap();
                }
                screen.key(deletion.0, deletion.1);
                assert_eq!(read(&screen)["length"].int(), 0);
                assert!(!read(&screen)["selected"].bool());
            }
        }
        screen.text("old");
        screen.key(0, 0x1d);
        screen.unicode(0, 1);
        screen.key(0x8000, 0x1d);
        screen.unicode(0, 'א' as u16);
        assert_eq!(screen.secret.0, "א".as_bytes());
        screen.key(0, 0x1d);
        screen.key(0, 0x1e);
        screen.key(0x8000, 0x1e);
        screen.key(0x8000, 0x1d);
        screen.key(0, 0x30);
        screen.key(0x8000, 0x30);
        assert_eq!(screen.secret.0, b"b");
        assert!(!screen.selected);
        screen.key(0, 0x0e);
        assert!(screen.secret.0.is_empty());
        screen.text("submit-selected");
        screen.key(0, 0x1d);
        screen.key(0, 0x1e);
        screen.key(0x8000, 0x1e);
        screen.key(0x8000, 0x1d);
        screen.key(0, 0x1c);
        assert_eq!(screen.submission().unwrap().0, b"submit-selected");
        assert!(!screen.selected);
        wait(&mut screen);
        // An older host never advertises partial frames or acknowledges them.
        // The upgraded renderer must keep producing complete images for it.
        let mut legacy = read(&screen);
        if let J::Object(fields) = &mut legacy { fields.remove("partialFrames"); }
        for next in [screen.seq + 1, screen.seq + 2] {
            if let J::Object(fields) = &mut legacy {
                fields.insert("seq".into(), (next as i64).into());
                fields.insert("length".into(), 4.into());
            }
            storage::atomic_write(&screen.root.join("state.json"), legacy.encode().as_bytes(), true).unwrap();
            let start = Instant::now();
            loop {
                let meta = J::parse(&storage::read(&screen.root.join("frame.json"), 1024).unwrap()).unwrap();
                if meta["seq"].int() == next as i64 { break; }
                assert!(start.elapsed() < Duration::from_secs(12), "legacy renderer stalled");
                std::thread::sleep(Duration::from_millis(2));
            }
            let bytes = storage::read(&screen.root.join("frame.png"), 64 * 1024 * 1024).unwrap();
            let image = Image::decode(&bytes, 1);
            assert_eq!((image.width, image.height), (1280, 720));
        }
    }
}
