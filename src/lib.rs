//! Rust backend; a minimal native adapter exposes Qt values to QML.
//! Cryptography and JSON parsing use system OpenSSL and json-c, with no Cargo dependencies.
mod clipboard;
mod cadence;
mod event;
mod gpu_image;
mod credentials;
mod crypto;
mod drop_protocol;
mod ffi;
mod files;
pub mod host;
mod input;
mod i18n;
mod localization;
mod interaction;
mod json;
mod launch;
mod memory;
mod microphone;
mod monitors;
mod native_graphics;
mod network_focus;
mod places;
mod ping;
mod pointer_lock;
mod pointer_mode;
mod preflight;
mod presentation;
mod rdp;
mod resolver;
mod session;
pub mod settings;
mod shortcuts;
mod shared_folder;
mod state;
mod storage;
mod surface;
mod transport;
mod taskbar;
mod history;
mod traffic;
mod vault;
pub mod wallet;
pub use resolver::resolve;
use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char, c_int};
use std::net::IpAddr;

#[derive(Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
}

pub fn endpoint(value: &str) -> Result<Endpoint, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("Enter a computer name or IP address.".into());
    }
    if value.chars().any(|c| c.is_whitespace() || c.is_control()) || value.starts_with('-') {
        return Err("The computer name cannot contain spaces or control characters.".into());
    }
    let (host, port) = if let Some(rest) = value.strip_prefix('[') {
        let (host, suffix) = rest
            .split_once(']')
            .ok_or("Close the IPv6 address with ].")?;
        if !matches!(host.parse::<IpAddr>(), Ok(IpAddr::V6(_))) {
            return Err("Invalid IPv6 address.".into());
        }
        let port = if suffix.is_empty() {
            3389
        } else {
            suffix
                .strip_prefix(':')
                .ok_or("Use [IPv6]:port.")?
                .parse::<u16>()
                .map_err(|_| "Invalid port; use 1-65535.")?
        };
        (host.to_owned(), port)
    } else if value.matches(':').count() > 1 {
        if !matches!(value.parse::<IpAddr>(), Ok(IpAddr::V6(_))) {
            return Err("Invalid IPv6 address; use [IPv6]:port for a custom port.".into());
        }
        (value.to_owned(), 3389)
    } else {
        let (host, port) = match value.rsplit_once(':') {
            Some((h, p)) => (
                h,
                p.parse::<u16>().map_err(|_| "Invalid port; use 1-65535.")?,
            ),
            None => (value, 3389),
        };
        if host.is_empty()
            || host.len() > 253
            || !host
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            return Err("Enter a valid DNS name, Windows computer name, or IP address.".into());
        }
        (host.to_owned(), port)
    };
    if port == 0 {
        return Err("The port must be between 1 and 65535.".into());
    }
    Ok(Endpoint { host, port })
}

type Config = BTreeMap<String, String>;
fn config(input: &str) -> Result<Config, String> {
    let mut config = Config::new();
    for line in input.lines().filter(|l| !l.is_empty()) {
        let (k, v) = line
            .split_once('\t')
            .ok_or("Invalid configuration record.")?;
        if v.contains(['\t', '\r', '\0']) {
            return Err("A setting contains an invalid control character.".into());
        }
        config.insert(k.to_owned(), v.to_owned());
    }
    Ok(config)
}
fn get<'a>(c: &'a Config, key: &str, default: &'a str) -> &'a str {
    c.get(key).map(String::as_str).unwrap_or(default)
}
fn yes(c: &Config, key: &str, default: bool) -> bool {
    get(c, key, if default { "1" } else { "0" }) == "1"
}

pub fn arguments(input: &str) -> Result<String, String> {
    let c = config(input)?;
    let ep = endpoint(get(&c, "computer", ""))?;
    let mut a = vec![
        "fnrdp".to_owned(),
        format!(
            "/v:{}:{}",
            if ep.host.contains(':') {
                format!("[{}]", ep.host)
            } else {
                ep.host.clone()
            },
            ep.port
        ),
    ];
    let width = get(&c, "width", "1280")
        .parse::<u32>()
        .map_err(|_| "Invalid desktop width.")?;
    let height = get(&c, "height", "720")
        .parse::<u32>()
        .map_err(|_| "Invalid desktop height.")?;
    if !(200..=8192).contains(&width) || !(200..=8192).contains(&height) {
        return Err("Desktop dimensions must be between 200 and 8192 pixels.".into());
    }
    a.push(format!("/size:{width}x{height}"));
    let bpp = get(&c, "colorDepth", "32");
    if !["16", "24", "32"].contains(&bpp) {
        return Err("Unsupported color depth.".into());
    }
    a.push(format!("/bpp:{bpp}"));
    let username = get(&c, "username", "");
    if !username.is_empty() {
        a.push(format!("/u:{username}"));
    }
    let domain = get(&c, "domain", "");
    if !domain.is_empty() {
        a.push(format!("/d:{domain}"));
    }
    let authentication_host = endpoint(get(&c, "originalComputer", get(&c, "computer", "")))?;
    if domain.is_empty()
        && !username.contains(['@', '\\'])
        && (authentication_host.host.parse::<IpAddr>().is_ok()
            || !authentication_host.host.contains('.'))
    {
        a.push("/auth-pkg-list:!kerberos,!u2u".into());
    }
    // Advertise a full-feature session without automatic appearance tuning.
    // Only explicit checkbox settings applied after parsing control appearance.
    a.push("/network:lan".into());
    // Bare /gfx disables AVC in system FreeRDP. Explicitly offer H.264 so
    // modern hosts can select AVC444, while older hosts retain their fallback.
    a.push("/gfx:AVC444,AVC420".into());
    // Negotiate these channels once; Rust gates data and runtime changes.
    a.push("/disp".into());
    a.push("+clipboard".into());
    match get(&c, "audio", "0") {
        "0" => a.push("/sound".into()),
        "1" => a.push("/audio-mode:1".into()),
        "2" => a.push("/audio-mode:2".into()),
        _ => return Err("Invalid audio playback mode.".into()),
    }
    if yes(&c, "microphone", false) {
        a.push("/microphone".into());
    }
    if yes(&c, "camera", false) {
        a.push("/dvc:rdpecam".into());
    }
    if yes(&c, "printers", false) {
        a.push("/printer".into());
    }
    if yes(&c, "smartcards", false) {
        a.push("/smartcard".into());
    }
    let drive = get(&c, "shareFolder", "");
    if !drive.is_empty() {
        if drive.contains(',') || !std::path::Path::new(drive).is_dir() {
            return Err("Choose an existing shared folder without commas in its path.".into());
        }
        a.push(format!("/drive:FNRDP,{drive}"));
    }
    if yes(&c, "admin", false) {
        a.push("/admin".into());
    }
    // Prefer extended NLA, then standard NLA, TLS and legacy RDP. The session
    // controller removes failed protocols from subsequent offers. Use one
    // comma-separated option: repeated /sec options retain only the last value.
    // RdpSecurity is enabled through the settings API. The CLI's rdp:on also
    // forces the standard RDP encryption layer before TLS has been selected.
    a.push("/sec:nla:on,tls:on,ext:on".into());
    a.push("+auto-reconnect".into());
    a.push("/auto-reconnect-max-retries:3".into());
    let gateway = get(&c, "gateway", "");
    if !gateway.is_empty() {
        let _ = endpoint(gateway)?;
        a.push(format!("/g:{gateway}"));
    }
    a.push("/log-level:WARN".into());
    Ok(a.join("\n"))
}

// Windows property names, FNRDP keys, type, default. Password blobs never cross
// the profile boundary; Windows DPAPI credentials cannot be used on Linux.
const PROFILE: &[(&str, &str, &str, &str)] = &[
    ("full address", "computer", "s", ""),
    ("username", "username", "s", ""),
    ("domain", "domain", "s", ""),
    ("desktopwidth", "width", "i", "1280"),
    ("desktopheight", "height", "i", "720"),
    ("session bpp", "colorDepth", "i", "32"),
    ("screen mode id", "screenMode", "i", "2"),
    ("use multimon", "useMultimon", "i", "1"),
    ("displayconnectionbar", "connectionBar", "i", "1"),
    ("dynamic resolution", "dynamicResolution", "i", "1"),
    ("redirectclipboard", "clipboard", "i", "1"),
    ("audiomode", "audio", "i", "0"),
    ("audiocapturemode", "microphone", "i", "0"),
    ("redirectprinters", "printers", "i", "0"),
    ("redirectsmartcards", "smartcards", "i", "0"),
    ("administrative session", "admin", "i", "0"),
    ("autoreconnection enabled", "reconnect", "i", "1"),
    ("authentication level", "authentication", "i", "2"),
    ("gatewayhostname", "gateway", "s", ""),
    ("disable wallpaper", "disableWallpaper", "i", "0"),
    ("allow font smoothing", "fontSmoothing", "i", "1"),
    ("disable full window drag", "disableDrag", "i", "0"),
    ("disable menu anims", "disableAnimations", "i", "0"),
    ("disable themes", "disableThemes", "i", "0"),
    ("bitmapcachepersistenable", "bitmapCache", "i", "1"),
    ("keyboardhook", "keyboardMode", "i", "1"),
    ("fnrdp shared folder", "shareFolder", "s", ""),
    ("fnrdp maximize to fullscreen", "maximizeToFullscreen", "i", "1"),
];

pub fn credential_identity(input: &str) -> Result<String, String> {
    let c = config(input)?;
    let ep = endpoint(get(&c, "computer", ""))?;
    let host = ep
        .host
        .parse::<IpAddr>()
        .map(|ip| ip.to_string())
        .unwrap_or_else(|_| ep.host.to_lowercase());
    let mut user = get(&c, "username", "").trim().to_lowercase();
    let mut domain = get(&c, "domain", "").trim().to_lowercase();
    if user.is_empty() {
        return Err("Enter a user name.".into());
    }
    if let Some((prefix, account)) = user.split_once('\\') {
        if domain.is_empty() || domain == prefix {
            domain = prefix.to_owned();
            user = account.to_owned();
        }
    }
    let gateway = get(&c, "gateway", "").trim().to_lowercase();
    if !gateway.is_empty() {
        endpoint(&gateway)?;
    }
    let mut identity = String::from("fnrdp-credentials-v1/");
    for field in [format!("{host}:{}", ep.port), domain, user, gateway] {
        identity.push_str(&format!("{}:{field}", field.len()));
    }
    Ok(identity)
}

/// Identifies a destination for its last successful account, without credentials.
pub fn connection_identity(input: &str) -> Result<String, String> {
    let c = config(input)?;
    let normalize = |value: &str| -> Result<String, String> {
        let ep = endpoint(value)?;
        let host = ep
            .host
            .parse::<IpAddr>()
            .map(|ip| ip.to_string())
            .unwrap_or_else(|_| ep.host.to_lowercase());
        Ok(format!("{host}:{}", ep.port))
    };
    let target = normalize(get(&c, "computer", ""))?;
    let gateway = get(&c, "gateway", "").trim();
    let gateway = if gateway.is_empty() {
        String::new()
    } else {
        normalize(gateway)?
    };
    Ok(format!(
        "fnrdp-connection-v1/{}:{target}{}:{gateway}",
        target.len(),
        gateway.len()
    ))
}

pub fn export_profile(input: &str) -> Result<String, String> {
    let c = config(input)?;
    let _ = arguments(input)?;
    let mut lines = Vec::new();
    for &(rdp, key, kind, default) in PROFILE {
        let value = get(&c, key, default);
        lines.push(format!("{rdp}:{kind}:{value}\r\n"));
    }
    lines.push(format!("camerastoredirect:s:{}\r\n", if yes(&c, "camera", false) { "*" } else { "" }));
    lines.push("enablecredsspsupport:i:1\r\n".into());
    lines.push("prompt for credentials:i:1\r\n".into());
    if !get(&c, "gateway", "").is_empty() {
        lines.push("gatewayusagemethod:i:1\r\n".into());
    }
    Ok(lines.concat())
}

pub fn import_profile(input: &str) -> Result<String, String> {
    let mut c = Config::new();
    for &(.., key, _, default) in PROFILE {
        c.insert(key.into(), default.into());
    }
    for line in input.trim_start_matches('\u{feff}').lines() {
        let mut parts = line.splitn(3, ':');
        let name = parts.next().unwrap_or("").trim().to_lowercase();
        let kind = parts.next().unwrap_or("");
        let value = parts.next().unwrap_or("").trim_end_matches('\r');
        if name == "camerastoredirect" {
            if kind != "s" || !matches!(value, "" | "*") { return Err("Only all-camera or disabled camera profiles are supported.".into()); }
            c.insert("camera".into(), if value == "*" { "1" } else { "0" }.into());
        }
        if let Some(&(_, key, expected, _)) = PROFILE.iter().find(|&&(rdp, ..)| rdp == name) {
            if kind != expected || value.contains(['\t', '\r', '\0']) {
                return Err(format!("Invalid RDP property: {name}"));
            }
            c.insert(key.into(), value.into());
        }
    }
    endpoint(get(&c, "computer", ""))?;
    Ok(c.iter().map(|(k, v)| format!("{k}\t{v}\n")).collect())
}

/// # Safety
/// `input` must point to a valid NUL-terminated UTF-8 string for this call.
/// The returned string must be released exactly once using fnrdp_string_free.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_core(operation: c_int, input: *const c_char) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        if input.is_null() {
            return Err("Missing input.".into());
        }
        let input = unsafe { CStr::from_ptr(input) }
            .to_str()
            .map_err(|_| "Invalid UTF-8.")?;
        match operation {
            0 => endpoint(input).map(|e| format!("{}\t{}", e.host, e.port)),
            1 => resolve(input),
            2 => arguments(input),
            3 => export_profile(input),
            4 => import_profile(input),
            5 => credential_identity(input),
            6 => connection_identity(input),
            7 => Ok(if input.is_empty() {
                String::new()
            } else {
                format!("rdp:{}", crypto::hex(&crypto::sha256(input.as_bytes())))
            }),
            8 => connection_identity(input).map(|s| crypto::hex(&crypto::sha256(s.as_bytes()))),
            9 => Ok(if files::valid_relative(input) {
                "1"
            } else {
                "0"
            }
            .into()),
            _ => Err("Unknown core operation.".into()),
        }
    })
    .unwrap_or_else(|_| Err("Unexpected core failure.".into()));
    let result = result.unwrap_or_else(|e| format!("!{e}"));
    CString::new(result.replace('\0', "")).unwrap().into_raw()
}

/// # Safety
/// `value` must be null or an unreleased pointer returned by fnrdp_core.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_string_free(value: *mut c_char) {
    if !value.is_null() {
        let owned = unsafe { CString::from_raw(value) };
        let length = owned.as_bytes().len();
        crypto::erase(unsafe { std::slice::from_raw_parts_mut(value.cast::<u8>(), length) });
        drop(owned);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resource_settings_round_trip_all_combinations_in_rdp_profiles() {
        let properties = [
            ("clipboard", "redirectclipboard:i:"),
            ("keyboardMode", "keyboardhook:i:"),
            ("printers", "redirectprinters:i:"),
            ("smartcards", "redirectsmartcards:i:"),
            ("microphone", "audiocapturemode:i:"),
            ("camera", "camerastoredirect:s:"),
        ];
        for mask in 0..64 {
            let mut input = String::from("computer\tlocalhost\n");
            for (index, (key, _)) in properties.iter().enumerate() {
                input.push_str(&format!("{key}\t{}\n", (mask >> index) & 1));
            }
            let profile = export_profile(&input).unwrap();
            let restored = config(&import_profile(&profile).unwrap()).unwrap();
            for (index, (key, property)) in properties.iter().enumerate() {
                let enabled = (mask >> index) & 1 != 0;
                assert_eq!(restored[*key], if enabled { "1" } else { "0" });
                let value = if *key == "camera" {
                    if enabled { "*" } else { "" }
                } else if enabled { "1" } else { "0" };
                assert!(profile.contains(&format!("{property}{value}\r\n")));
            }
        }
    }
    #[test]
    fn camera_sharing_is_opt_in_and_profile_restrictions_never_broaden() {
        assert!(!arguments("computer\tlocalhost\n").unwrap().contains("/dvc:rdpecam"));
        assert!(arguments("computer\tlocalhost\ncamera\t1\n").unwrap().contains("/dvc:rdpecam"));
        let profile = export_profile("computer\tlocalhost\ncamera\t1\n").unwrap();
        assert!(profile.contains("camerastoredirect:s:*\r\n"));
        assert_eq!(config(&import_profile(&profile).unwrap()).unwrap()["camera"], "1");
        assert_eq!(config(&import_profile("full address:s:localhost\r\ncamerastoredirect:s:\r\n").unwrap()).unwrap()["camera"], "0");
        for value in ["camerastoredirect:s:usb-selected-device\n", "camerastoredirect:i:1\n"] {
            assert!(import_profile(value).is_err());
        }
    }
    #[test]
    fn multi_monitor_profile_and_display_channel() {
        let profile = export_profile("computer\tlocalhost\n").unwrap();
        assert!(profile.contains("use multimon:i:1"));
        let loaded = import_profile("full address:s:localhost\nuse multimon:i:0\n").unwrap();
        assert!(loaded.contains("useMultimon\t0"));
        let args =
            arguments("computer\tlocalhost\ndynamicResolution\t0\nuseMultimon\t1\n").unwrap();
        assert!(args.contains("/disp"));
    }
    #[test]
    fn hostnames_ips_ports() {
        assert_eq!(endpoint(" DESKTOP-D61H0EF ").unwrap().port, 3389);
        assert_eq!(endpoint("rdp.example.com:3390").unwrap().port, 3390);
        assert_eq!(endpoint("[2001:db8::1]:3391").unwrap().host, "2001:db8::1");
        assert_eq!(endpoint("2001:db8::1").unwrap().port, 3389);
        for bad in [
            "",
            "-bad",
            "host:0",
            "host:65536",
            "host;id",
            "host\n/u:other",
            "a b",
            "[wrong]",
        ] {
            assert!(endpoint(bad).is_err(), "{bad}");
        }
    }
    #[test]
    fn profiles_round_trip_no_passwords() {
        let profile =
            export_profile("computer\tDESKTOP-D61H0EF\nusername\tDOMAIN\\mai\npassword\tsecret\n")
                .unwrap();
        assert!(!profile.contains("secret"));
        let c = config(&import_profile(&profile).unwrap()).unwrap();
        assert_eq!(c["computer"], "DESKTOP-D61H0EF");
        assert_eq!(c["username"], "DOMAIN\\mai");
        assert_eq!(c["screenMode"], "2");
        assert_eq!(c["maximizeToFullscreen"], "1");
        let legacy = export_profile("computer\thost\nmaximizeToFullscreen\t0\n").unwrap();
        assert!(legacy.contains("fnrdp maximize to fullscreen:i:0\r\n"));
        let loaded = config(&import_profile(&legacy).unwrap()).unwrap();
        assert_eq!(loaded["maximizeToFullscreen"], "0");
    }
    #[test]
    fn profile_preserves_certificate_policy_and_administrative_session_request() {
        for authentication in [0, 1, 2] {
            let wire = format!(
                "computer\thost\nusername\tuser\nauthentication\t{authentication}\nadmin\t1\n"
            );
            let profile = export_profile(&wire).unwrap();
            assert!(profile.contains(&format!("authentication level:i:{authentication}\r\n")));
            assert!(profile.contains("administrative session:i:1\r\n"));
            let loaded = config(&import_profile(&profile).unwrap()).unwrap();
            assert_eq!(loaded["authentication"], authentication.to_string());
            assert_eq!(loaded["admin"], "1");
        }
    }
    #[test]
    fn old_profiles_and_options_cannot_launch_an_alternate_program() {
        let old = "computer\thost\nprogram\tstale.exe\nworkingDirectory\tC:\\old\n";
        assert!(!arguments(old).unwrap().contains("/shell"));
        let profile = export_profile(old).unwrap();
        assert!(!profile.contains("alternate shell"));
        assert!(!profile.contains("shell working directory"));
        let loaded = config(
            &import_profile("full address:s:host\nalternate shell:s:stale.exe\nshell working directory:s:C:\\old\n").unwrap(),
        ).unwrap();
        assert!(!loaded.contains_key("program"));
        assert!(!loaded.contains_key("workingDirectory"));
    }
    #[test]
    fn legacy_profile_cannot_disable_automatic_security_negotiation() {
        let wire =
            import_profile("full address:s:host\nusername:s:user\nenablecredsspsupport:i:0\n")
                .unwrap();
        assert!(!config(&wire).unwrap().contains_key("nla"));
        assert!(
            export_profile(&wire)
                .unwrap()
                .contains("enablecredsspsupport:i:1\r\n")
        );
    }
    #[test]
    fn rdp_string_colons_and_password_blobs() {
        let c = config(
            &import_profile(
                "full address:s:host:3390\nusername:s:user@example.com\npassword 51:b:123456\n",
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(c["computer"], "host:3390");
        assert!(!c.contains_key("password"));
    }
    #[test]
    fn rejects_argument_injection_and_bad_dimensions() {
        assert!(arguments("computer\thost\nwidth\t1\n").is_err());
        assert!(arguments("computer\thost\nusername\tmai\t/v:other\n").is_err());
        let args = arguments("computer\thost\nusername\tuser & value\n").unwrap();
        assert!(args.lines().any(|l| l == "/u:user & value"));
    }
    #[test]
    fn preserves_domain_authentication_after_name_resolution() {
        let args =
            arguments("computer\t192.0.2.1\noriginalComputer\tpc.example.com\nusername\tmai\n")
                .unwrap();
        assert!(!args.contains("auth-pkg-list"));
        let args = arguments("computer\tpc\nusername\tEXAMPLE\\mai\n").unwrap();
        assert!(!args.contains("auth-pkg-list"));
        let args = arguments("computer\tpc\nusername\tmai\n").unwrap();
        assert!(args.contains("/auth-pkg-list:!kerberos,!u2u"));
    }
    #[test]
    fn wallet_identity_normalizes_and_separates_accounts() {
        let key = credential_identity("computer\tDESKTOP\nusername\tACME\\Mai\n").unwrap();
        assert_eq!(
            key,
            credential_identity("computer\tdesktop:3389\nusername\tmai\ndomain\tacme\n").unwrap()
        );
        for change in [
            "computer\tdesktop:3390\nusername\tACME\\Mai\n",
            "computer\tdesktop\nusername\tother\ndomain\tacme\n",
            "computer\tdesktop\nusername\tmai\ndomain\tother\n",
            "computer\tdesktop\nusername\tmai\ndomain\tacme\ngateway\tgw.example.com\n",
        ] {
            assert_ne!(key, credential_identity(change).unwrap());
        }
        assert!(credential_identity("computer\tdesktop\n").is_err());
        assert!(!key.contains("password"));
    }

    #[test]
    fn saved_account_destinations_normalize_and_stay_separate() {
        let key = connection_identity("computer\tDESKTOP\nusername\tmai\n").unwrap();
        assert_eq!(
            key,
            connection_identity("computer\tdesktop:3389\nusername\tother\n").unwrap()
        );
        assert_eq!(
            connection_identity("computer\t[2001:0db8::1]:3389\n").unwrap(),
            connection_identity("computer\t2001:db8::1\n").unwrap()
        );
        for change in [
            "computer\tother\n",
            "computer\tdesktop:3390\n",
            "computer\tdesktop\ngateway\tgw\n",
        ] {
            assert_ne!(key, connection_identity(change).unwrap());
        }
        assert!(connection_identity("computer\t\n").is_err());
    }
}
