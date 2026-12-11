//! Application configuration, account selection and successful-login policy.
//! Rust owns persistence; the Qt adapter only converts values and emits signals.
use crate::{
    Config, arguments, config, connection_identity, credential_identity,
    crypto::{self, Secret},
    export_profile, import_profile,
    json::J,
    storage,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
struct LoginAttempt {
    target: String,
    user: String,
    domain: String,
    identity: String,
    computer: String,
    gateway: String,
}
pub struct AppState {
    settings: BTreeMap<String, J>,
    options: Config,
    recents: Vec<String>,
    selected: String,
    username_saved: bool,
    state: String,
    message: String,
    rejected: bool,
    using_saved: bool,
    attempt: Option<LoginAttempt>,
    pending: Option<(String, Secret)>,
    multimon: bool,
    file_clipboard: bool,
    display_control: bool,
    clipboard_channel: bool,
    max_monitors: i64,
    session_options: Config,
}
const DEFAULTS: &[(&str, &str)] = &[
    ("computer", ""),
    ("username", ""),
    ("domain", ""),
    ("width", "1280"),
    ("height", "720"),
    ("colorDepth", "32"),
    ("screenMode", "2"),
    ("useMultimon", "1"),
    ("connectionBar", "1"),
    ("hideConnectionBarHandle", "0"),
    ("dynamicResolution", "1"),
    ("maximizeToFullscreen", "1"),
    ("clipboard", "1"),
    ("audio", "0"),
    ("microphone", "0"),
    ("camera", "0"),
    ("printers", "0"),
    ("smartcards", "0"),
    ("shareFolder", ""),
    ("admin", "0"),
    ("reconnect", "1"),
    ("authentication", "2"),
    ("gateway", ""),
    ("disableWallpaper", "0"),
    ("fontSmoothing", "1"),
    ("disableDrag", "0"),
    ("disableAnimations", "0"),
    ("disableThemes", "0"),
    ("bitmapCache", "1"),
    ("keyboardMode", "1"),
];
impl AppState {
    pub fn new(settings: J) -> Self {
        let mut settings = settings.map();
        settings.remove("options/nla");
        settings.remove("options/program");
        settings.remove("options/workingDirectory");
        if !settings.contains_key("window/tabVersion") {
            if let Some(tab) = settings.get("window/tab") {
                let current = match tab.int() {
                    3 => 0,
                    4 => 3,
                    5 => 4,
                    other => other.clamp(0, 4),
                };
                settings.insert("window/tab".into(), current.into());
            }
            settings.insert("window/tabVersion".into(), 1.into());
        }
        if !settings.contains_key("connectionBar/sizingVersion") {
            if settings
                .get("connectionBar/width")
                .is_some_and(|v| v.num() == 660.0)
            {
                settings.insert("connectionBar/width".into(), 0.into());
            }
            settings.insert("connectionBar/sizingVersion".into(), 1.into());
        }
        settings.remove("options/network");
        let mut options = Config::new();
        for (key, value) in DEFAULTS {
            options.insert(
                (*key).into(),
                settings
                    .get(&format!("options/{key}"))
                    .map(J::text)
                    .unwrap_or_else(|| (*value).into()),
            );
        }
        let mut recents = Vec::<String>::new();
        if let Some(values) = settings.get("recentComputers") {
            for computer in values.arr() {
                let name = computer.str().trim();
                if !name.is_empty()
                    && !name.contains(['\n', '\r'])
                    && !recents
                        .iter()
                        .any(|r| r.to_lowercase() == name.to_lowercase())
                    && recents.len() < 8
                {
                    recents.push(name.into());
                }
            }
        }
        let mut app = Self {
            settings,
            options,
            recents,
            selected: String::new(),
            username_saved: false,
            state: "idle".into(),
            message: String::new(),
            rejected: false,
            using_saved: false,
            attempt: None,
            pending: None,
            multimon: false,
            file_clipboard: false,
            display_control: false,
            clipboard_channel: false,
            max_monitors: 0,
            session_options: Config::new(),
        };
        if app.setting("accounts/version", 0.into()).int() >= 1 {
            app.select_account();
        }
        app
    }
    fn setting(&self, key: &str, default: J) -> J {
        self.settings.get(key).cloned().unwrap_or(default)
    }
    pub fn wire(&self) -> String {
        self.options
            .iter()
            .map(|(k, v)| format!("{k}\t{v}\n"))
            .collect()
    }
    fn identity(&self) -> String {
        credential_identity(&self.wire()).unwrap_or_default()
    }
    fn connection_key(&self) -> String {
        connection_identity(&self.wire())
            .map(|s| crypto::hex(&crypto::sha256(s.as_bytes())))
            .unwrap_or_default()
    }
    fn option(&self, key: &str) -> &str {
        self.options.get(key).map(String::as_str).unwrap_or("")
    }
    fn select_account(&mut self) {
        let target = self.connection_key();
        if target == self.selected && !target.is_empty() {
            return;
        }
        self.selected = target.clone();
        let prefix = format!("accounts/{target}/");
        self.username_saved =
            !target.is_empty() && self.settings.contains_key(&format!("{prefix}username"));
        for key in ["username", "domain"] {
            self.options.insert(
                key.into(),
                if self.username_saved {
                    self.setting(&format!("{prefix}{key}"), "".into()).text()
                } else {
                    String::new()
                },
            );
        }
    }
    fn remember_computer(&mut self) {
        let computer = self.option("computer").trim().to_owned();
        self.recents
            .retain(|r| r.to_lowercase() != computer.to_lowercase());
        self.recents.insert(0, computer);
        self.recents.truncate(8);
    }
    fn remember_account(&mut self) {
        if let Some(LoginAttempt {
            target,
            user,
            domain,
            identity,
            computer,
            gateway,
        }) = &self.attempt
        {
            if !target.is_empty() {
                self.settings
                    .insert(format!("accounts/{target}/username"), user.clone().into());
                self.settings
                    .insert(format!("accounts/{target}/domain"), domain.clone().into());
                self.settings.insert(
                    format!("accounts/{target}/computer"),
                    computer.clone().into(),
                );
                self.settings
                    .insert(format!("accounts/{target}/gateway"), gateway.clone().into());
                let key = format!("accounts/{target}/identities");
                let mut identities = self.setting(&key, J::Array(vec![])).arr().to_vec();
                if !identities.iter().any(|i| i.str() == identity) {
                    identities.push(identity.clone().into());
                }
                self.settings.insert(key, J::Array(identities));
                if self.selected == *target
                    && self.option("username") == user
                    && self.option("domain") == domain
                {
                    self.username_saved = true;
                }
            }
        }
    }
    fn forget_connection(&mut self, computer: &str) -> Result<Vec<J>, String> {
        let destination = connection_identity(&format!("computer\t{computer}\n"))?;
        let same_host = |other: &str| {
            connection_identity(&format!("computer\t{other}\n")).is_ok_and(|id| id == destination)
        };
        let mut gateways = BTreeSet::from([String::new(), self.option("gateway").into()]);
        for (key, value) in &self.settings {
            if key.starts_with("accounts/") && key.ends_with("/gateway") {
                gateways.insert(value.text());
            }
        }
        let mut identities = BTreeSet::new();
        for gateway in gateways {
            let wire = format!("computer\t{computer}\ngateway\t{gateway}\n");
            let Ok(destination) = connection_identity(&wire) else {
                continue;
            };
            let target = crypto::hex(&crypto::sha256(destination.as_bytes()));
            let prefix = format!("accounts/{target}/");
            let user = self.setting(&format!("{prefix}username"), "".into()).text();
            if !user.is_empty() {
                let domain = self.setting(&format!("{prefix}domain"), "".into()).text();
                if let Ok(identity) =
                    credential_identity(&format!("{wire}username\t{user}\ndomain\t{domain}\n"))
                {
                    identities.insert(identity);
                }
            }
            for identity in self
                .setting(&format!("{prefix}identities"), J::Array(vec![]))
                .arr()
            {
                identities.insert(identity.text());
            }
            self.settings.retain(|key, _| !key.starts_with(&prefix));
        }
        if same_host(self.option("computer")) {
            let identity = self.identity();
            if !identity.is_empty() {
                identities.insert(identity);
            }
            self.options.insert("computer".into(), String::new());
            self.selected.clear();
            self.username_saved = false;
            self.options.insert("username".into(), String::new());
            self.options.insert("domain".into(), String::new());
        }
        self.recents.retain(|name| !same_host(name));
        Ok(identities.into_iter().map(J::from).collect())
    }
    fn validate(&mut self, require_username: bool) -> Result<(), String> {
        self.rejected = false;
        arguments(&self.wire())?;
        if require_username && self.option("username").trim().is_empty() {
            return Err("Enter a user name before connecting.".into());
        }
        Ok(())
    }
    pub fn view(&self) -> J {
        let edge = self.setting("connectionBar/edge", "top".into()).text();
        let valid_edge = ["top", "right", "bottom", "left"].contains(&edge.as_str());
        let offset = self.setting("connectionBar/offset", 0.5.into()).num();
        let width = self.setting("connectionBar/width", 0.into()).num();
        let valid = valid_edge
            && offset.is_finite()
            && (0.0..=1.0).contains(&offset)
            && width.is_finite()
            && (width == 0.0 || (160.0..=8192.0).contains(&width));
        let window = J::obj([
            (
                "expanded",
                self.setting("window/expanded", false.into()).bool().into(),
            ),
            (
                "compactWidth",
                self.setting("window/compactWidth", 760.into()),
            ),
            (
                "compactHeight",
                self.setting("window/compactHeight", 400.into()),
            ),
            (
                "expandedWidth",
                self.setting("window/expandedWidth", 800.into()),
            ),
            (
                "expandedHeight",
                self.setting("window/expandedHeight", 740.into()),
            ),
            ("tab", self.setting("window/tab", 0.into())),
        ]);
        let bar = J::obj([
            ("valid", valid.into()),
            (
                "edge",
                if valid_edge {
                    edge.into()
                } else {
                    "top".into()
                },
            ),
            (
                "offset",
                if offset.is_finite() {
                    offset.clamp(0.0, 1.0).into()
                } else {
                    0.5.into()
                },
            ),
            (
                "width",
                if width.is_finite() {
                    (if width == 0.0 {
                        0.0
                    } else {
                        width.clamp(160.0, 8192.0)
                    })
                    .into()
                } else {
                    0.into()
                },
            ),
            (
                "pinned",
                self.setting("connectionBar/pinned", true.into())
                    .bool()
                    .into(),
            ),
        ]);
        J::obj([
            (
                "config",
                J::Object(
                    self.options
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone().into()))
                        .collect(),
                ),
            ),
            ("window", window),
            ("bar", bar),
            (
                "confirmDisconnect",
                self.setting("preferences/confirmDisconnect", true.into()),
            ),
            (
                "recents",
                J::Array(self.recents.iter().map(|s| s.clone().into()).collect()),
            ),
            ("usernameSaved", self.username_saved.into()),
            ("state", self.state.clone().into()),
            ("message", self.message.clone().into()),
            ("credentialsRejected", self.rejected.into()),
            ("identity", self.identity().into()),
            (
                "needsMigration",
                (self.setting("accounts/version", 0.into()).int() < 1).into(),
            ),
            ("fileClipboardAvailable", self.file_clipboard.into()),
            (
                "sessionCapabilities",
                J::obj([
                    (
                        "securityProtocol",
                        if self.state == "connected" {
                            crate::session::selected_security_protocol()
                                .map(|protocol| J::from(protocol as i64))
                                .unwrap_or(J::Null)
                        } else {
                            J::Null
                        },
                    ),
                    ("displayControl", self.display_control.into()),
                    ("clipboard", self.clipboard_channel.into()),
                    ("files", self.file_clipboard.into()),
                    ("maxMonitors", self.max_monitors.into()),
                    ("multiMonitor", self.multimon.into()),
                ]),
            ),
            (
                "reconnectRequired",
                (self.state == "connected"
                    && RECONNECT_OPTIONS
                        .iter()
                        .any(|k| self.session_options.get(*k) != self.options.get(*k)))
                .into(),
            ),
        ])
    }
    fn snapshot(&self) -> J {
        let mut flat = self.settings.clone();
        for (key, value) in &self.options {
            flat.insert(format!("options/{key}"), value.clone().into());
        }
        flat.insert(
            "recentComputers".into(),
            J::Array(self.recents.iter().map(|s| s.clone().into()).collect()),
        );
        J::Object(flat)
    }
    pub fn call(&mut self, input: &J) -> J {
        let mut effects = BTreeMap::new();
        let result = (|| -> Result<(), String> {
            match input["op"].str() {
                "view" => {}
                "persist" => crate::settings::save(&self.snapshot())?,
                "snapshot" => {
                    effects.insert("settings".into(), self.snapshot());
                }
                "migrate" => {
                    if self.setting("accounts/version", 0.into()).int() < 1 {
                        let target = self.connection_key();
                        if input["found"].bool() && !target.is_empty() {
                            for key in ["username", "domain"] {
                                self.settings.insert(
                                    format!("accounts/{target}/{key}"),
                                    self.option(key).into(),
                                );
                            }
                        }
                        self.settings.insert("accounts/version".into(), 1.into());
                        self.select_account();
                    }
                }
                "discard-pending-session-settings" => {
                    for key in RECONNECT_OPTIONS {
                        if let Some(value) = self.session_options.get(*key) {
                            self.options.insert((*key).into(), value.clone());
                        }
                    }
                }
                "set-option" => {
                    let key = input["key"].str();
                    let text = input["value"].text();
                    if !self.options.contains_key(key) || text.contains(['\n', '\r', '\t', '\0']) {
                        return Err("Invalid connection setting.".into());
                    }
                    if self.option(key) != text {
                        self.options.insert(key.into(), text);
                        if key == "computer" || key == "gateway" {
                            self.select_account();
                        } else if key == "username" || key == "domain" {
                            self.username_saved = false;
                        }
                    }
                }
                "edit-username" => {
                    self.username_saved = false;
                }
                "disconnect-confirmation" => {
                    self.settings.insert(
                        "preferences/confirmDisconnect".into(),
                        input["enabled"].bool().into(),
                    );
                }
                "window" => {
                    let expanded = input["expanded"].bool();
                    let prefix = if expanded { "expanded" } else { "compact" };
                    self.settings.insert(
                        format!("window/{prefix}Width"),
                        input["width"]
                            .int()
                            .clamp(if expanded { 780 } else { 720 }, 8192)
                            .into(),
                    );
                    self.settings.insert(
                        format!("window/{prefix}Height"),
                        input["height"]
                            .int()
                            .clamp(if expanded { 660 } else { 400 }, 8192)
                            .into(),
                    );
                    self.settings
                        .insert("window/expanded".into(), expanded.into());
                    self.settings
                        .insert("window/tab".into(), input["tab"].int().clamp(0, 4).into());
                }
                "bar" => {
                    let edge = input["edge"].str();
                    let offset = input["offset"].num();
                    let width = input["width"].num();
                    if !["top", "right", "bottom", "left"].contains(&edge)
                        || !offset.is_finite()
                        || !width.is_finite()
                    {
                        return Err("Invalid connection bar placement.".into());
                    }
                    self.settings
                        .insert("connectionBar/edge".into(), edge.into());
                    self.settings
                        .insert("connectionBar/offset".into(), offset.clamp(0.0, 1.0).into());
                    self.settings.insert(
                        "connectionBar/width".into(),
                        (if width == 0.0 {
                            0.0
                        } else {
                            width.clamp(160.0, 8192.0)
                        })
                        .into(),
                    );
                    self.settings
                        .insert("connectionBar/pinned".into(), input["pinned"].bool().into());
                }
                "validate" => {
                    self.validate(input["requireUsername"].bool())?;
                }
                "forget-connection" => {
                    effects.insert(
                        "forgetIdentities".into(),
                        J::Array(self.forget_connection(input["computer"].str())?),
                    );
                }
                "preflight-begin" => {
                    self.validate(false)?;
                    self.state = "connecting".into();
                    self.message = format!("Checking {}…", self.option("computer"));
                    effects.insert("probeWire".into(), self.wire().into());
                    effects.insert("probeTarget".into(), self.connection_key().into());
                }
                "preflight-result" => {
                    if input["cancelled"].bool() || input["target"].str() != self.connection_key() {
                        self.state = "idle".into();
                        self.message.clear();
                    } else if !input["error"].str().is_empty() {
                        self.state = "error".into();
                        self.message = input["error"].text();
                    } else {
                        self.state = "idle".into();
                        self.message.clear();
                        effects.insert("requestPassword".into(), true.into());
                    }
                }
                "begin" => {
                    self.validate(true)?;
                    self.session_options = self.options.clone();
                    self.display_control = false;
                    self.clipboard_channel = false;
                    self.max_monitors = 0;
                    self.file_clipboard = false;
                    self.remember_computer();
                    self.pending = None;
                    self.attempt = Some(LoginAttempt {
                        target: self.connection_key(),
                        user: self.option("username").into(),
                        domain: self.option("domain").into(),
                        identity: self.identity(),
                        computer: self.option("computer").into(),
                        gateway: self.option("gateway").into(),
                    });
                    self.using_saved = input["savedPassword"].bool();
                    if input["remember"].bool() {
                        self.pending = Some((
                            self.identity(),
                            Secret(input["password"].str().as_bytes().to_vec()),
                        ));
                    }
                    self.state = "connecting".into();
                    self.message = "Preparing connection…".into();
                }
                "status" => {
                    self.state = input["state"].text();
                    self.message = input["message"].text();
                    match self.state.as_str() {
                        "connected" => {
                            if let Some(options) = crate::session::active_options() {
                                for key in RECONNECT_OPTIONS {
                                    if options.has(key) {
                                        self.session_options
                                            .insert((*key).into(), options[key].text());
                                    }
                                }
                            }
                            self.remember_account();
                            if let Some((identity, password)) = self.pending.take() {
                                effects.insert(
                                    "remember".into(),
                                    J::obj([
                                        ("identity", identity.into()),
                                        ("password", password.text().into()),
                                    ]),
                                );
                            }
                        }
                        "error" | "disconnected" => {
                            self.pending = None;
                            self.display_control = false;
                            self.clipboard_channel = false;
                            self.max_monitors = 0;
                            self.file_clipboard = false;
                        }
                        _ => {}
                    }
                }
                "auth-rejected" => {
                    self.rejected = true;
                    if self.using_saved {
                        if let Some(attempt) = &self.attempt {
                            effects
                                .insert("rejectIdentity".into(), attempt.identity.clone().into());
                        }
                    }
                }
                "file-clipboard" => {
                    self.file_clipboard = input["available"].bool();
                }
                "session-capabilities" => {
                    if input.has("displayControl") {
                        self.display_control = input["displayControl"].bool();
                    }
                    if input.has("clipboard") {
                        self.clipboard_channel = input["clipboard"].bool();
                    }
                    if input.has("maxMonitors") {
                        self.max_monitors = input["maxMonitors"].int().clamp(0, 16);
                    }
                }
                "manual-resolution" => {
                    let width = input["width"].int();
                    let height = input["height"].int();
                    if self.state != "connected" || !self.display_control || self.multimon {
                        return Err("Resolution changes are unavailable for this session.".into());
                    }
                    if !(200..=8192).contains(&width)
                        || !(200..=8192).contains(&height)
                        || width * height > 64_000_000
                    {
                        return Err("Choose a resolution between 200 and 8192 pixels, within 64 million pixels.".into());
                    }
                    self.options
                        .insert("width".into(), (width & !1).to_string());
                    self.options.insert("height".into(), height.to_string());
                    self.options.insert("dynamicResolution".into(), "0".into());
                    effects.insert("width".into(), (width & !1).into());
                    effects.insert("height".into(), height.into());
                }
                "multimon" => {
                    self.multimon = input["active"].bool();
                }
                "can-resize" => {
                    effects.insert(
                        "allowed".into(),
                        (self.state == "connected"
                            && !self.multimon
                            && self.option("dynamicResolution") == "1")
                            .into(),
                    );
                }
                "can-drop" => {
                    effects.insert(
                        "allowed".into(),
                        (self.state == "connected"
                            && self.file_clipboard
                            && self.option("clipboard") == "1")
                            .into(),
                    );
                }
                "open-profile" => {
                    let path = Path::new(input["path"].str());
                    if !path.is_absolute() {
                        return Err("Choose a local connection file.".into());
                    }
                    let bytes = storage::read(path, 1024 * 1024)?;
                    let text = decode_profile(&bytes)?;
                    self.options = config(&import_profile(&text)?)?;
                    self.selected = self.connection_key();
                    self.username_saved = false;
                }
                "save-profile" => {
                    let text = export_profile(&self.wire())?;
                    let mut path = input["path"].text();
                    if !Path::new(&path).is_absolute() {
                        return Err("Choose a local connection file.".into());
                    }
                    if !path.to_lowercase().ends_with(".rdp") {
                        path.push_str(".rdp");
                    }
                    let mut bytes = vec![0xff, 0xfe];
                    for ch in text.encode_utf16() {
                        bytes.extend(ch.to_le_bytes());
                    }
                    storage::atomic_write(Path::new(&path), &bytes, false)?;
                }
                _ => return Err("Unknown backend operation.".into()),
            }
            Ok(())
        })();
        if let Err(e) = &result {
            if ["validate", "begin", "preflight-begin"].contains(&input["op"].str()) {
                self.state = "error".into();
                self.message = e.clone();
            }
        }
        let mut response = self.view().map();
        response.extend(effects);
        response.insert("ok".into(), result.is_ok().into());
        response.insert("error".into(), result.err().unwrap_or_default().into());
        J::Object(response)
    }
}
pub(crate) const RECONNECT_OPTIONS: &[&str] = &[
    "audio",
    "microphone",
    "camera",
    "printers",
    "smartcards",
    "shareFolder",
    "colorDepth",
    "disableWallpaper",
    "fontSmoothing",
    "disableDrag",
    "disableAnimations",
    "disableThemes",
    "bitmapCache",
];
fn decode_profile(bytes: &[u8]) -> Result<String, String> {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        if bytes.len() % 2 != 0 {
            return Err("Could not decode this RDP file.".into());
        }
        let little = bytes[0] == 0xff;
        let chars = bytes[2..]
            .chunks_exact(2)
            .map(|b| {
                if little {
                    u16::from_le_bytes([b[0], b[1]])
                } else {
                    u16::from_be_bytes([b[0], b[1]])
                }
            })
            .collect::<Vec<_>>();
        String::from_utf16(&chars).map_err(|_| "Could not decode this RDP file.".into())
    } else {
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| "Could not decode this RDP file.".into())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcut_forwarding_defaults_on_and_keeps_an_explicit_opt_out() {
        let state = AppState::new(J::obj([]));
        assert_eq!(state.view()["config"]["keyboardMode"].str(), "1");
        let off = AppState::new(J::obj([
            ("options/keyboardMode", "0".into()),
            ("options/computer", "192.0.2.1".into()),
        ]));
        assert_eq!(
            AppState::new(off.snapshot()).view()["config"]["keyboardMode"].str(),
            "0"
        );
        assert!(
            export_profile(&off.wire())
                .unwrap()
                .contains("keyboardhook:i:0")
        );
    }
    #[test]
    fn removed_security_switch_is_not_restored_or_saved() {
        let state = AppState::new(J::obj([("options/nla", "0".into())]));
        assert!(!state.snapshot().has("options/nla"));
        assert!(!config(&state.wire()).unwrap().contains_key("nla"));
        assert!(
            !AppState::new(state.snapshot())
                .snapshot()
                .has("options/nla")
        );
    }
    #[test]
    fn removed_program_settings_and_tab_migrate_once() {
        for (old, expected) in [(0, 0), (1, 1), (2, 2), (3, 0), (4, 3), (5, 4)] {
            let state = AppState::new(J::obj([
                ("window/tab", old.into()),
                ("options/program", "stale.exe".into()),
                ("options/workingDirectory", "C:\\old".into()),
            ]));
            assert_eq!(state.view()["window"]["tab"].int(), expected);
            assert!(!state.snapshot().has("options/program"));
            assert!(!state.snapshot().has("options/workingDirectory"));
            assert_eq!(
                AppState::new(state.snapshot()).view()["window"]["tab"].int(),
                expected
            );
        }
    }
    #[test]
    fn automatic_bar_width_migrates_only_the_previous_default() {
        for (saved, expected) in [(660, 0), (900, 900)] {
            let state = AppState::new(J::obj([("connectionBar/width", saved.into())]));
            assert_eq!(state.view()["bar"]["width"].int(), expected);
            assert_eq!(
                AppState::new(state.snapshot()).view()["bar"]["width"].int(),
                expected
            );
        }
        let state = AppState::new(J::obj([
            ("connectionBar/width", 660.into()),
            ("connectionBar/sizingVersion", 1.into()),
        ]));
        assert_eq!(state.view()["bar"]["width"].int(), 660);
        assert_eq!(AppState::new(J::obj([])).view()["bar"]["width"].int(), 0);
    }
    #[test]
    fn session_changes_require_reconnect_only_for_negotiated_settings() {
        let mut state = AppState::new(J::obj([]));
        option(&mut state, "computer", "host");
        option(&mut state, "username", "user");
        state.call(&J::obj([("op", "begin".into())]));
        state.call(&J::obj([
            ("op", "status".into()),
            ("state", "connected".into()),
        ]));
        for key in ["clipboard", "useMultimon", "dynamicResolution", "reconnect", "maximizeToFullscreen"] {
            option(&mut state, key, "0");
            assert!(!state.view()["reconnectRequired"].bool(), "{key}");
        }
        for key in RECONNECT_OPTIONS {
            let original = state.option(key).to_string();
            let new = match *key {
                "shareFolder" => "/tmp".to_string(),
                "colorDepth" => "16".to_string(),
                _ => if original == "1" { "0" } else { "1" }.into(),
            };
            option(&mut state, key, &new);
            assert!(state.view()["reconnectRequired"].bool(), "{key}");
            state.call(&J::obj([("op", "discard-pending-session-settings".into())]));
            assert_eq!(state.option(key), original);
            assert_eq!(state.option("clipboard"), "0");
            assert!(!state.view()["reconnectRequired"].bool());
        }
        option(&mut state, "printers", "1");
        state.call(&J::obj([("op", "begin".into())]));
        state.call(&J::obj([
            ("op", "status".into()),
            ("state", "connected".into()),
        ]));
        assert!(!state.view()["reconnectRequired"].bool());
    }
    #[test]
    fn manual_resolution_requires_a_connected_single_monitor_server() {
        let mut state = AppState::new(J::obj([]));
        let resize = J::obj([
            ("op", "manual-resolution".into()),
            ("width", 1279.into()),
            ("height", 720.into()),
        ]);
        assert!(!state.call(&resize)["ok"].bool());
        state.call(&J::obj([
            ("op", "status".into()),
            ("state", "connected".into()),
        ]));
        assert!(!state.call(&resize)["ok"].bool());
        state.call(&J::obj([
            ("op", "session-capabilities".into()),
            ("displayControl", true.into()),
            ("maxMonitors", 16.into()),
        ]));
        assert!(state.call(&resize)["ok"].bool());
        assert_eq!(state.option("width"), "1278");
        assert_eq!(state.option("dynamicResolution"), "0");
        state.call(&J::obj([
            ("op", "multimon".into()),
            ("active", true.into()),
        ]));
        assert!(!state.call(&resize)["ok"].bool());
        state.call(&J::obj([
            ("op", "status".into()),
            ("state", "disconnected".into()),
        ]));
        assert!(!state.view()["sessionCapabilities"]["displayControl"].bool());
    }
    #[test]
    fn disconnect_confirmation_is_global_and_survives_restart() {
        let mut state = AppState::new(J::obj([]));
        assert!(state.view()["confirmDisconnect"].bool());
        let result = state.call(&J::obj([
            ("op", "disconnect-confirmation".into()),
            ("enabled", false.into()),
        ]));
        assert!(result["ok"].bool());
        let mut restarted = AppState::new(state.snapshot());
        assert!(!restarted.view()["confirmDisconnect"].bool());
        option(&mut restarted, "computer", "other.example.com");
        assert!(!restarted.view()["confirmDisconnect"].bool());
        // Connection files neither export nor replace this application preference.
        let profile = export_profile(&restarted.wire()).unwrap();
        assert!(!profile.contains("confirmDisconnect"));
        restarted.options = config(&import_profile(&profile).unwrap()).unwrap();
        assert!(!restarted.view()["confirmDisconnect"].bool());
        restarted.call(&J::obj([
            ("op", "disconnect-confirmation".into()),
            ("enabled", true.into()),
        ]));
        assert!(AppState::new(restarted.snapshot()).view()["confirmDisconnect"].bool());
    }
    fn option(state: &mut AppState, key: &str, value: &str) {
        assert!(
            state.call(&J::obj([
                ("op", "set-option".into()),
                ("key", key.into()),
                ("value", value.into()),
            ]))["ok"]
                .bool()
        );
    }
    #[test]
    fn history_is_bounded_and_removal_forgets_all_known_accounts() {
        let mut state = AppState::new(J::obj([
            ("accounts/version", 1.into()),
            (
                "recentComputers",
                J::Array((0..15).map(|i| format!("host-{i}").into()).collect()),
            ),
        ]));
        assert_eq!(state.view()["recents"].arr().len(), 8);
        let mut removed = Vec::new();
        let mut retained = String::new();
        for (host, gateway, user) in [
            ("host-0", "", "alice"),
            ("HOST-0:3389", "", "bob"),
            ("host-0", "gateway.example", "carol"),
            ("host-1", "", "other"),
        ] {
            option(&mut state, "gateway", gateway);
            option(&mut state, "computer", host);
            option(&mut state, "username", user);
            let id = state.identity();
            if host == "host-1" {
                retained = id;
            } else {
                removed.push(id);
            }
            assert!(
                state.call(&J::obj([
                    ("op", "begin".into()),
                    ("password", "secret".into())
                ]))["ok"]
                    .bool()
            );
            state.call(&J::obj([
                ("op", "status".into()),
                ("state", "connected".into()),
            ]));
            assert_eq!(state.view()["recents"].arr().len(), 8);
        }
        option(&mut state, "computer", "host-0");
        option(&mut state, "gateway", "bad gateway!");
        let result = state.call(&J::obj([
            ("op", "forget-connection".into()),
            ("computer", "HOST-0:3389".into()),
        ]));
        assert!(result["ok"].bool());
        for id in removed {
            assert!(
                result["forgetIdentities"]
                    .arr()
                    .iter()
                    .any(|v| v.str() == id)
            );
        }
        assert!(
            !result["forgetIdentities"]
                .arr()
                .iter()
                .any(|v| v.str() == retained)
        );
        assert_eq!(state.option("computer"), "");
        assert_eq!(state.option("username"), "");
        assert_eq!(state.option("gateway"), "bad gateway!");
        assert!(!state.snapshot().encode().contains("alice"));
        let mut restarted = AppState::new(state.snapshot());
        option(&mut restarted, "gateway", "");
        option(&mut restarted, "computer", "host-0");
        assert_eq!(restarted.option("username"), "");
        option(&mut restarted, "computer", "host-1");
        assert_eq!(restarted.option("username"), "other");
        assert!(
            restarted.view()["recents"]
                .arr()
                .iter()
                .all(|v| !v.str().to_lowercase().starts_with("host-0"))
        );
    }
    #[test]
    fn credentials_wait_for_successful_preflight_for_current_destination() {
        for (cancelled, changed, error) in [
            (true, false, ""),
            (false, true, ""),
            (false, false, "Unreachable"),
            (false, false, ""),
        ] {
            let mut state = AppState::new(J::obj([("accounts/version", 1.into())]));
            option(&mut state, "computer", "localhost");
            let begin = state.call(&J::obj([("op", "preflight-begin".into())]));
            assert!(begin["ok"].bool());
            assert!(!begin.has("requestPassword"));
            if changed {
                option(&mut state, "computer", "different-host");
            }
            let result = state.call(&J::obj([
                ("op", "preflight-result".into()),
                ("target", begin["probeTarget"].clone()),
                ("cancelled", cancelled.into()),
                ("error", error.into()),
            ]));
            assert_eq!(
                result["requestPassword"].bool(),
                !cancelled && !changed && error.is_empty()
            );
        }
    }
    #[test]
    fn password_saving_requires_explicit_consent_and_success() {
        for consent in [None, Some(false), Some(true)] {
            for outcome in ["connected", "error", "disconnected"] {
                let mut state = AppState::new(J::obj([
                    ("accounts/version", 1.into()),
                    ("options/computer", "localhost".into()),
                    ("options/username", "test-user".into()),
                ]));
                // Account selection clears an unknown destination's user name.
                state.call(&J::obj([
                    ("op", "set-option".into()),
                    ("key", "username".into()),
                    ("value", "test-user".into()),
                ]));
                let mut begin = J::obj([
                    ("op", "begin".into()),
                    ("password", "explicit-consent-test-secret".into()),
                ])
                .map();
                if let Some(consent) = consent {
                    begin.insert("remember".into(), consent.into());
                }
                let initial = state.call(&J::Object(begin));
                assert!(initial["ok"].bool());
                assert!(!initial.has("remember"));
                let finished = state.call(&J::obj([
                    ("op", "status".into()),
                    ("state", outcome.into()),
                ]));
                assert_eq!(
                    finished.has("remember"),
                    consent == Some(true) && outcome == "connected"
                );
                assert!(
                    !state
                        .snapshot()
                        .encode()
                        .contains("explicit-consent-test-secret")
                );
                // A later status update cannot save a previously failed/cancelled
                // attempt, or repeat a write after one successful opt-in save.
                let later = state.call(&J::obj([
                    ("op", "status".into()),
                    ("state", "connected".into()),
                ]));
                assert!(!later.has("remember"));
            }
        }
    }
    #[test]
    fn accounts_do_not_leak_to_new_hosts_and_only_success_saves() {
        let mut s = AppState::new(J::obj([("accounts/version", 1.into())]));
        s.call(&J::obj([
            ("op", "set-option".into()),
            ("key", "computer".into()),
            ("value", "DESKTOP-D61H0EF".into()),
        ]));
        s.call(&J::obj([
            ("op", "set-option".into()),
            ("key", "username".into()),
            ("value", "mrprinter".into()),
        ]));
        let begin = J::obj([
            ("op", "begin".into()),
            ("remember", true.into()),
            ("password", "test password".into()),
            ("savedPassword", false.into()),
        ]);
        assert!(s.call(&begin)["ok"].bool());
        let saved = s.call(&J::obj([
            ("op", "status".into()),
            ("state", "connected".into()),
            ("message", "connected".into()),
        ]));
        assert_eq!(saved["remember"]["password"].str(), "test password");
        assert!(saved["usernameSaved"].bool());
        let new = s.call(&J::obj([
            ("op", "set-option".into()),
            ("key", "computer".into()),
            ("value", "192.0.2.4".into()),
        ]));
        assert_eq!(new["config"]["username"].str(), "");
        let back = s.call(&J::obj([
            ("op", "set-option".into()),
            ("key", "computer".into()),
            ("value", "desktop-d61h0ef".into()),
        ]));
        assert_eq!(back["config"]["username"].str(), "mrprinter");
        assert!(back["usernameSaved"].bool());
        s.call(&begin);
        let failure = s.call(&J::obj([
            ("op", "status".into()),
            ("state", "error".into()),
            ("message", "failure".into()),
        ]));
        assert!(!failure.has("remember"));
    }
    #[test]
    fn profile_utf16_and_invalid_bytes() {
        let text = "full address:s:localhost\r\n";
        let mut bytes = vec![0xff, 0xfe];
        for ch in text.encode_utf16() {
            bytes.extend(ch.to_le_bytes());
        }
        assert_eq!(decode_profile(&bytes).unwrap(), text);
        assert!(decode_profile(&[0xff, 0xfe, 0]).is_err());
        assert!(decode_profile(&[0xff]).is_err());
    }
}
