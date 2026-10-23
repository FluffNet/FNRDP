//! XDG preferences, including migration of the old Qt INI serialization.
use crate::{json::J, storage};
use std::{collections::BTreeMap, path::PathBuf};

pub fn xdg(variable: &str, fallback: &str) -> PathBuf {
    std::env::var_os(variable)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(fallback)
        })
}
pub fn path() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("FNRDP/fnrdp.conf")
}
pub fn vault_path() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("FNRDP/credentials.vault")
}
pub fn load() -> Result<J, String> {
    let current = path();
    for candidate in [
        current.clone(),
        current.with_file_name("config.ini"),
        xdg("XDG_CONFIG_HOME", ".config").join("FluffLinux/FNRDP.conf"),
    ] {
        if candidate.exists() {
            let text = String::from_utf8(storage::read(&candidate, 1024 * 1024)?)
                .map_err(|_| "Invalid preferences encoding.")?;
            let value = decode(&text)?;
            if candidate != current {
                save(&value)?;
            }
            return Ok(value);
        }
    }
    Ok(J::Object(BTreeMap::new()))
}
pub fn save(value: &J) -> Result<(), String> {
    let _lock = preferences_lock()?;
    let mut values = value.map();
    // A running client may have loaded its preferences before the host KCM
    // changed authentication. Preserve the latest host settings on client saves.
    if let Ok(bytes) = storage::read(&path(), 1024 * 1024) {
        if let Ok(current) = decode(&String::from_utf8_lossy(&bytes)) {
            for (key, value) in current.map() {
                if key.starts_with("host/") {
                    values.insert(key, value);
                }
            }
        }
    }
    storage::atomic_write(&path(), encode(&J::Object(values)).as_bytes(), true)
}
pub fn save_host(mode: &str) -> Result<(), String> {
    if !matches!(mode, "tls" | "nla" | "legacy" | "off") {
        return Err("Invalid host authentication mode".into());
    }
    let initial = load()?;
    let _lock = preferences_lock()?;
    let mut values = match storage::read(&path(), 1024 * 1024) {
        Ok(bytes) => decode(&String::from_utf8_lossy(&bytes))?.map(),
        Err(_) => initial.map(),
    };
    values.insert("host/enabled".into(), (mode != "off").into());
    if mode != "off" {
        values.insert("host/authentication".into(), mode.into());
    }
    storage::atomic_write(&path(), encode(&J::Object(values)).as_bytes(), true)
}
fn preferences_lock() -> Result<storage::Lock, String> {
    let location = path();
    std::fs::create_dir_all(location.parent().ok_or("Invalid preferences path")?)
        .map_err(|e| e.to_string())?;
    storage::Lock::acquire(&location)
}
fn unescape(text: &str) -> Vec<u8> {
    let mut result = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            let mut bytes = [0; 4];
            result.extend_from_slice(c.encode_utf8(&mut bytes).as_bytes());
            continue;
        }
        let c = chars.next().unwrap_or('\\');
        if c == 'x' {
            let mut value = 0;
            let mut count = 0;
            while count < 2 && chars.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                value = value * 16 + chars.next().unwrap().to_digit(16).unwrap();
                count += 1;
            }
            result.push(value as u8);
        } else {
            result.push(match c {
                '0' => 0,
                'n' => b'\n',
                'r' => b'\r',
                't' => b'\t',
                _ => c as u8,
            });
        }
    }
    result
}
fn variant(bytes: &[u8]) -> Option<J> {
    fn u32_at(bytes: &[u8], at: &mut usize) -> Option<u32> {
        let value = u32::from_be_bytes(bytes.get(*at..*at + 4)?.try_into().ok()?);
        *at += 4;
        Some(value)
    }
    fn value(bytes: &[u8], at: &mut usize) -> Option<J> {
        let kind = u32_at(bytes, at)?;
        *at += 1;
        match kind {
            9 | 11 => {
                let count = u32_at(bytes, at)?;
                if count > 1024 {
                    return None;
                }
                let mut result = Vec::new();
                for _ in 0..count {
                    result.push(if kind == 9 {
                        value(bytes, at)?
                    } else {
                        qstring(bytes, at)?
                    });
                }
                Some(J::Array(result))
            }
            10 => qstring(bytes, at),
            _ => None,
        }
    }
    fn qstring(bytes: &[u8], at: &mut usize) -> Option<J> {
        let count = u32_at(bytes, at)? as usize;
        if count > 1024 * 1024 || count % 2 != 0 {
            return None;
        }
        let data = bytes.get(*at..*at + count)?;
        *at += count;
        let units: Vec<_> = data
            .chunks_exact(2)
            .map(|b| u16::from_be_bytes([b[0], b[1]]))
            .collect();
        String::from_utf16(&units).ok().map(J::String)
    }
    value(bytes, &mut 0)
}
fn list(raw: &str) -> Vec<J> {
    let mut result = Vec::new();
    let mut token = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for c in raw.chars() {
        if escaped {
            token.push('\\');
            token.push(c);
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
        } else if c == ',' && !quoted {
            result.push(
                String::from_utf8_lossy(&unescape(token.trim()))
                    .into_owned()
                    .into(),
            );
            token.clear();
        } else {
            token.push(c)
        }
    }
    if escaped {
        token.push('\\')
    }
    if !token.is_empty() {
        result.push(
            String::from_utf8_lossy(&unescape(token.trim()))
                .into_owned()
                .into(),
        )
    }
    result
}
pub fn decode(text: &str) -> Result<J, String> {
    let mut result = BTreeMap::new();
    let mut group = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(s) = line.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
            group = if s == "General" {
                String::new()
            } else {
                s.into()
            };
            continue;
        }
        let (key, raw) = line.split_once('=').ok_or("Invalid preference line.")?;
        let key = key.trim().replace('\\', "/");
        let key = if group.is_empty() {
            key
        } else {
            format!("{group}/{key}")
        };
        let raw = raw.trim();
        let value = if let Some(v) = raw.strip_prefix("@Json(").and_then(|v| v.strip_suffix(')')) {
            J::parse(v.as_bytes())?
        } else if raw == "@Invalid()" {
            if key == "recentComputers" || key.ends_with("/identities") {
                J::Array(vec![])
            } else {
                J::Null
            }
        } else if let Some(v) = raw
            .strip_prefix("@Variant(")
            .and_then(|v| v.strip_suffix(')'))
        {
            variant(&unescape(v)).ok_or("Unsupported legacy preference value.")?
        } else if key == "recentComputers" || key.ends_with("/identities") {
            J::Array(list(raw))
        } else if raw == "true" || raw == "false" {
            J::Bool(raw == "true")
        } else if let Ok(n) = raw.parse::<f64>() {
            if n.is_finite() {
                J::Number(n)
            } else {
                return Err("Invalid preference number.".into());
            }
        } else {
            String::from_utf8(unescape(raw.trim_matches('"')))
                .map_err(|_| "Invalid preference text.")?
                .into()
        };
        result.insert(key, value);
    }
    Ok(J::Object(result))
}
pub fn encode(value: &J) -> String {
    let mut groups: BTreeMap<String, Vec<(String, J)>> = BTreeMap::new();
    for (key, value) in value.map() {
        let (group, name) = key.split_once('/').unwrap_or(("General", &key));
        groups
            .entry(group.into())
            .or_default()
            .push((name.into(), value));
    }
    let mut text = String::new();
    for (group, values) in groups {
        text += &format!("[{group}]\n");
        for (key, value) in values {
            let encoded = match &value {
                J::Bool(_) | J::Number(_) => value.encode(),
                J::String(s)
                    if !s.is_empty()
                        && !s.starts_with('@')
                        && !s.contains(['\\', '\n', '\r', '"', ','])
                        && s.trim() == s =>
                {
                    s.clone()
                }
                _ => format!("@Json({})", value.encode()),
            };
            text += &format!("{key}={encoded}\n");
        }
        text.push('\n');
    }
    text
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_preferences_accounts_and_unicode() {
        let v = J::obj([
            ("options/computer", "desktop.example.com".into()),
            ("options/username", "DOMAIN\\user".into()),
            (
                "recentComputers",
                J::Array(vec!["host".into(), "[::1]:3390".into()]),
            ),
            ("accounts/identities", J::Array(vec!["café\nשלום".into()])),
            ("window/expanded", true.into()),
            ("connectionBar/offset", 0.5.into()),
        ]);
        assert_eq!(decode(&encode(&v)).unwrap(), v);
    }
    #[test]
    fn legacy_ini_migrates_lists_and_paths() {
        let v=decode("[General]\nrecentComputers=one, \"two,three\"\n[options]\nusername=DOMAIN\\\\user\n[accounts]\nidentities=@Variant(\\0\\0\\0\\x9\\0\\0\\0\\0\\x1\\0\\0\\0\\xa\\0\\0\\0\\0\\x2\\0a)\n").unwrap();
        assert_eq!(v["recentComputers"].arr().len(), 2);
        assert_eq!(v["options/username"].str(), "DOMAIN\\user");
        assert_eq!(v["accounts/identities"].arr()[0].str(), "a");
    }
}
