//! Preserve playback-only ALSA controls across native-seat device removal.
//! Use the installed ALSA library; no mixer executable or extra crate is needed.
use crate::json::J;
use std::{
    collections::BTreeSet,
    ffi::{CStr, CString, c_char, c_int, c_long, c_uint, c_void},
    fs,
    path::Path,
    ptr,
};

type Handle = *mut c_void;
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> Handle;
    fn dlsym(library: Handle, name: *const c_char) -> Handle;
    fn dlclose(library: Handle) -> c_int;
}
macro_rules! alsa_api {
    ($($field:ident: $signature:ty => $symbol:literal),* $(,)?) => {
        struct Api { library: Handle, $($field: $signature),* }
        impl Api {
            fn load() -> Option<Self> {
                unsafe {
                    let library = dlopen(c"libasound.so.2".as_ptr(), 2);
                    if library.is_null() { return None; }
                    $(let $field = dlsym(library, concat!($symbol, "\0").as_ptr().cast());
                      if $field.is_null() { dlclose(library); return None; })*
                    Some(Self { library, $($field: std::mem::transmute::<Handle, $signature>($field)),* })
                }
            }
        }
        impl Drop for Api { fn drop(&mut self) { unsafe { dlclose(self.library); } } }
    }
}
alsa_api! {
    open: unsafe extern "C" fn(*mut Handle, c_int) -> c_int => "snd_mixer_open",
    close: unsafe extern "C" fn(Handle) -> c_int => "snd_mixer_close",
    attach: unsafe extern "C" fn(Handle, *const c_char) -> c_int => "snd_mixer_attach",
    register: unsafe extern "C" fn(Handle, Handle, *mut Handle) -> c_int => "snd_mixer_selem_register",
    load: unsafe extern "C" fn(Handle) -> c_int => "snd_mixer_load",
    first: unsafe extern "C" fn(Handle) -> Handle => "snd_mixer_first_elem",
    next: unsafe extern "C" fn(Handle) -> Handle => "snd_mixer_elem_next",
    name: unsafe extern "C" fn(Handle) -> *const c_char => "snd_mixer_selem_get_name",
    index: unsafe extern "C" fn(Handle) -> c_uint => "snd_mixer_selem_get_index",
    active: unsafe extern "C" fn(Handle) -> c_int => "snd_mixer_selem_is_active",
    channel: unsafe extern "C" fn(Handle, c_int) -> c_int => "snd_mixer_selem_has_playback_channel",
    volume: unsafe extern "C" fn(Handle) -> c_int => "snd_mixer_selem_has_playback_volume",
    common_volume: unsafe extern "C" fn(Handle) -> c_int => "snd_mixer_selem_has_common_volume",
    switch: unsafe extern "C" fn(Handle) -> c_int => "snd_mixer_selem_has_playback_switch",
    common_switch: unsafe extern "C" fn(Handle) -> c_int => "snd_mixer_selem_has_common_switch",
    range: unsafe extern "C" fn(Handle, *mut c_long, *mut c_long) -> c_int => "snd_mixer_selem_get_playback_volume_range",
    read_volume: unsafe extern "C" fn(Handle, c_int, *mut c_long) -> c_int => "snd_mixer_selem_get_playback_volume",
    read_switch: unsafe extern "C" fn(Handle, c_int, *mut c_int) -> c_int => "snd_mixer_selem_get_playback_switch",
    write_volume: unsafe extern "C" fn(Handle, c_int, c_long) -> c_int => "snd_mixer_selem_set_playback_volume",
    write_switch: unsafe extern "C" fn(Handle, c_int, c_int) -> c_int => "snd_mixer_selem_set_playback_switch",
}
struct Mixer<'a> {
    api: &'a Api,
    handle: Handle,
}
impl<'a> Mixer<'a> {
    fn open(api: &'a Api, card: u32) -> Option<Self> {
        let device = CString::new(format!("hw:{card}")).ok()?;
        let mut handle = ptr::null_mut();
        unsafe {
            if (api.open)(&mut handle, 0) < 0 {
                return None;
            }
            let mixer = Self { api, handle };
            if (api.attach)(handle, device.as_ptr()) < 0
                || (api.register)(handle, ptr::null_mut(), ptr::null_mut()) < 0
                || (api.load)(handle) < 0
            {
                return None;
            }
            Some(mixer)
        }
    }
    fn elements(&self, mut visit: impl FnMut(Handle, &str, u32)) {
        unsafe {
            let mut element = (self.api.first)(self.handle);
            while !element.is_null() {
                let name = (self.api.name)(element);
                if (self.api.active)(element) > 0
                    && !name.is_null()
                    && let Ok(name) = CStr::from_ptr(name).to_str()
                {
                    visit(element, name, (self.api.index)(element));
                }
                element = (self.api.next)(element);
            }
        }
    }
}
impl Drop for Mixer<'_> {
    fn drop(&mut self) {
        unsafe {
            (self.api.close)(self.handle);
        }
    }
}
fn identity(card: u32) -> Option<String> {
    let base = format!("/sys/class/sound/card{card}");
    let id = fs::read_to_string(Path::new(&base).join("id")).ok()?;
    let device = fs::canonicalize(Path::new(&base).join("device")).ok()?;
    Some(format!("{}:{}", id.trim(), device.display()))
}
fn volume_value(saved: &J, min: c_long, max: c_long) -> Option<c_long> {
    if !matches!(saved, J::Number(_)) {
        return None;
    }
    let value = saved.num();
    (value.is_finite() && value.fract() == 0.0 && value >= min as f64 && value <= max as f64)
        .then_some(value as c_long)
}
pub(super) fn snapshot() -> J {
    let Some(api) = Api::load() else {
        return J::Null;
    };
    let cards: BTreeSet<u32> = fs::read_to_string("/proc/asound/pcm")
        .unwrap_or_default()
        .lines()
        .filter(|line| line.contains("playback "))
        .filter_map(|line| line.split_once('-')?.0.trim().parse().ok())
        .collect();
    let mut saved = Vec::new();
    for card in cards {
        let Some(identity) = identity(card) else {
            continue;
        };
        let Some(mixer) = Mixer::open(&api, card) else {
            continue;
        };
        let mut controls = Vec::new();
        mixer.elements(|element, name, index| unsafe {
            // Common capture/playback controls must never be changed here.
            let volume = (api.volume)(element) > 0 && (api.common_volume)(element) == 0;
            let switch = (api.switch)(element) > 0 && (api.common_switch)(element) == 0;
            let (mut min, mut max) = (0, 0);
            let volume = volume && (api.range)(element, &mut min, &mut max) >= 0 && min <= max;
            let mut channels = Vec::new();
            for channel in 0..=31 {
                if (api.channel)(element, channel) <= 0 {
                    continue;
                }
                let (mut level, mut enabled) = (0, 0);
                let level = if volume && (api.read_volume)(element, channel, &mut level) >= 0 {
                    (level as i64).into()
                } else {
                    J::Null
                };
                let enabled = if switch && (api.read_switch)(element, channel, &mut enabled) >= 0 {
                    (enabled != 0).into()
                } else {
                    J::Null
                };
                if !matches!((&level, &enabled), (J::Null, J::Null)) {
                    channels.push(J::obj([
                        ("channel", channel.into()),
                        ("volume", level),
                        ("enabled", enabled),
                    ]));
                }
            }
            if !channels.is_empty() {
                controls.push(J::obj([
                    ("name", name.into()),
                    ("index", (index as i64).into()),
                    ("min", (min as i64).into()),
                    ("max", (max as i64).into()),
                    ("channels", J::Array(channels)),
                ]));
            }
        });
        saved.push(J::obj([
            ("identity", identity.into()),
            ("controls", J::Array(controls)),
        ]));
    }
    J::Array(saved)
}
pub(super) fn restore(saved: &J, card: u32) -> Result<usize, String> {
    let Some(identity) = identity(card) else {
        return Ok(0);
    };
    let Some(saved) = saved.arr().iter().find(|s| s["identity"].str() == identity) else {
        return Ok(0);
    };
    let api = Api::load().ok_or("ALSA playback mixer library is unavailable")?;
    let mixer = Mixer::open(&api, card).ok_or("Cannot reopen the saved playback mixer")?;
    let mut restored = 0;
    let mut failed = false;
    mixer.elements(|element, name, index| unsafe {
        let Some(control) = saved["controls"]
            .arr()
            .iter()
            .find(|s| s["name"].str() == name && s["index"].int() == i64::from(index))
        else {
            return;
        };
        let volume = (api.volume)(element) > 0 && (api.common_volume)(element) == 0;
        let switch = (api.switch)(element) > 0 && (api.common_switch)(element) == 0;
        let (mut min, mut max) = (0, 0);
        let volume = volume
            && (api.range)(element, &mut min, &mut max) >= 0
            && control["min"].int() == min as i64
            && control["max"].int() == max as i64;
        for channel in control["channels"].arr() {
            let index = channel["channel"].int();
            if !(0..=31).contains(&index) || (api.channel)(element, index as c_int) <= 0 {
                continue;
            }
            if volume && let Some(value) = volume_value(&channel["volume"], min, max) {
                let mut current = 0;
                if (api.read_volume)(element, index as c_int, &mut current) < 0
                    || (current != value && (api.write_volume)(element, index as c_int, value) < 0)
                {
                    failed = true;
                } else {
                    restored += 1;
                }
            }
            if switch && let J::Bool(enabled) = channel["enabled"] {
                let mut current = 0;
                let value = c_int::from(enabled);
                if (api.read_switch)(element, index as c_int, &mut current) < 0
                    || (current != value && (api.write_switch)(element, index as c_int, value) < 0)
                {
                    failed = true;
                } else {
                    restored += 1;
                }
            }
        }
    });
    if failed {
        Err("Could not restore a saved playback mixer control".into())
    } else {
        Ok(restored)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires an authorized ALSA playback card in FNRDP_TEST_MIXER_CARD"]
    fn physical_playback_snapshot_replays_identical_levels_without_capture_controls() {
        let card: u32 = std::env::var("FNRDP_TEST_MIXER_CARD")
            .unwrap()
            .parse()
            .unwrap();
        let key = identity(card).unwrap();
        let before = snapshot();
        let saved = before
            .arr()
            .iter()
            .find(|s| s["identity"].str() == key)
            .unwrap();
        assert!(!saved["controls"].arr().is_empty());
        assert!(restore(&before, card).unwrap() > 0);
        let after = snapshot();
        let current = after
            .arr()
            .iter()
            .find(|s| s["identity"].str() == key)
            .unwrap();
        assert_eq!(saved, current);
        println!(
            "Saved and replayed {} playback controls on the authorized card",
            saved["controls"].arr().len()
        );
    }
    #[test]
    fn saved_gain_must_be_an_exact_number_inside_the_current_hardware_range() {
        assert_eq!(volume_value(&175.into(), 0, 175), Some(175));
        assert_eq!(volume_value(&0.into(), 0, 175), Some(0));
        for value in [
            J::Null,
            "175".into(),
            true.into(),
            (-1).into(),
            176.into(),
            1.5.into(),
        ] {
            assert_eq!(volume_value(&value, 0, 175), None);
        }
    }
}
