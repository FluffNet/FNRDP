//! Translation lookup and formatted-message policy. Qt only marshals strings.
use crate::{ffi::string, i18n, json::J};
use std::{
    collections::BTreeMap,
    ffi::{CStr, c_char},
    fs,
    path::PathBuf,
    sync::{OnceLock, RwLock},
};

#[derive(Default)]
struct Catalog {
    messages: BTreeMap<String, J>,
}
fn catalog() -> &'static RwLock<Catalog> {
    static CATALOG: OnceLock<RwLock<Catalog>> = OnceLock::new();
    CATALOG.get_or_init(|| RwLock::new(Catalog::default()))
}
fn initialize(input: &J) -> J {
    let choices = i18n::application_catalogs(
        input["languages"]
            .arr()
            .iter()
            .map(|v| v.str().to_owned())
            .collect(),
    );
    let mut directories: Vec<PathBuf> = input["directories"]
        .arr()
        .iter()
        .map(|v| PathBuf::from(v.str()))
        .collect();
    if let Some(path) = std::env::var_os("FNRDP_TRANSLATION_DIR") {
        directories.insert(0, path.into());
    }
    directories.push("/usr/share/fnrdp/translations".into());
    let mut selected = "en".to_owned();
    let mut rtl = false;
    let mut messages = BTreeMap::new();
    for choice in choices {
        if choice.name == "en" {
            break;
        }
        let data = directories.iter().find_map(|directory| {
            let bytes = fs::read(directory.join(format!("{}.json", choice.name))).ok()?;
            match J::parse(&bytes).ok()? {
                J::Object(values) => Some(values),
                _ => None,
            }
        });
        if let Some(data) = data {
            if messages.is_empty() {
                selected = choice.name;
                rtl = choice.right_to_left;
            }
            for (source, translation) in data {
                messages.entry(source).or_insert(translation);
            }
        }
    }
    // Format authored templates before inserting host data. Addresses and other
    // arguments must never be reinterpreted as measurement syntax.
    for value in messages.values_mut() {
        if let J::String(text) = value {
            *text = paragraph(std::mem::take(text), rtl);
        }
    }
    *catalog().write().unwrap() = Catalog { messages };
    J::obj([("language", selected.into()), ("rtl", rtl.into())])
}
fn translated(messages: &BTreeMap<String, J>, source: &str) -> Option<String> {
    if let Some(J::String(value)) = messages.get(source) {
        return Some(value.clone());
    }
    // Backend statuses are already formatted before Qt sees them. Match only
    // authored templates; host names, error codes and paths remain verbatim.
    let mut best: Option<(usize, String)> = None;
    for (template, translation) in messages {
        if !template.contains("%1") {
            continue;
        }
        if let Some(arguments) = match_template(template, source) {
            let text = format_translation(translation.str(), &arguments);
            let score = template.len() - arguments.len() * 2;
            if best.as_ref().is_none_or(|(previous, _)| score > *previous) {
                best = Some((score, text));
            }
        }
    }
    if let Some((_, text)) = best {
        return Some(text);
    }
    if source.contains('\n') {
        let mut changed = false;
        let lines: Vec<_> = source
            .lines()
            .map(|line| match translated(messages, line) {
                Some(text) => {
                    changed = true;
                    text
                }
                None => line.into(),
            })
            .collect();
        if changed {
            return Some(lines.join("\n"));
        }
    }
    None
}
fn format_translation(template: &str, arguments: &[String]) -> String {
    // Scan the authored template once. Data containing "%1" must remain data,
    // even when the translation changes the order of its placeholders.
    let mut result = String::new();
    let mut chars = template.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '%' {
            if let Some(index) = chars.peek().and_then(|c| c.to_digit(10)) {
                if let Some(argument) = index.checked_sub(1).and_then(|i| arguments.get(i as usize))
                {
                    result.push_str(argument);
                    chars.next();
                    continue;
                }
            }
        }
        result.push(character);
    }
    result
}
fn match_template(template: &str, source: &str) -> Option<Vec<String>> {
    let mut rest = source;
    let mut remaining = template;
    let mut arguments = Vec::new();
    for index in 1..=9 {
        let marker = format!("%{index}");
        let Some((prefix, tail)) = remaining.split_once(&marker) else {
            return (rest == remaining && !arguments.is_empty()).then_some(arguments);
        };
        rest = rest.strip_prefix(prefix)?;
        let next = format!("%{}", index + 1);
        let suffix = tail.split(&next).next().unwrap_or(tail);
        if suffix.is_empty() {
            if tail.is_empty() {
                arguments.push(rest.into());
                return Some(arguments);
            }
            return None;
        }
        let end = if tail.contains(&next) {
            rest.find(suffix)?
        } else {
            rest.strip_suffix(suffix)?.len()
        };
        arguments.push(rest[..end].into());
        rest = &rest[end..];
        remaining = tail;
    }
    None
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_localization_init(input: *const c_char) -> *mut c_char {
    let result = if input.is_null() {
        J::Null
    } else {
        let bytes = unsafe { CStr::from_ptr(input) }.to_bytes();
        J::parse(bytes).unwrap_or(J::Null)
    };
    string(initialize(&result).encode())
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_translate(source: *const c_char) -> *mut c_char {
    if source.is_null() {
        return string(String::new());
    }
    let text = unsafe { CStr::from_ptr(source) }.to_string_lossy();
    let guard = catalog().read().unwrap();
    let value = translated(&guard.messages, &text).unwrap_or_default();
    string(value)
}
fn paragraph(value: String, right_to_left: bool) -> String {
    if !right_to_left {
        return value;
    }
    let value = isolate_measurements(value);
    // A sentence beginning with a protocol name such as TLS still belongs to
    // the RTL paragraph. Do not alter standalone identifiers or catalog data.
    let rtl_text = value
        .chars()
        .any(|c| matches!(c as u32, 0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff));
    if rtl_text {
        format!("\u{200f}{value}")
    } else {
        value
    }
}
fn number_start(value: &str, end: usize) -> Option<usize> {
    let bytes = value.as_bytes();
    let mut start = end;
    let mut digits = false;
    while start > 0 && (bytes[start - 1].is_ascii_digit() || bytes[start - 1] == b'.') {
        start -= 1;
        digits |= bytes[start].is_ascii_digit();
    }
    if !digits {
        return None;
    }
    if start > 0 && matches!(bytes[start - 1], b'%' | b'<' | b'-') {
        start -= 1;
    }
    if start > 0 && bytes[start - 1].is_ascii_alphanumeric() {
        return None;
    }
    Some(start)
}
fn isolate_measurements(value: String) -> String {
    let mut spans = Vec::new();
    for unit in ["KB/s", "fps", "Hz", "ms", "bit"] {
        for (at, _) in value.match_indices(unit) {
            let end = at + unit.len();
            if value
                .as_bytes()
                .get(end)
                .is_some_and(u8::is_ascii_alphanumeric)
            {
                continue;
            }
            if let Some(start) = number_start(&value, value[..at].trim_end().len()) {
                spans.push((start, end));
            }
        }
    }
    for (at, _) in value.match_indices('×') {
        let Some(start) = number_start(&value, value[..at].trim_end().len()) else {
            continue;
        };
        let tail = &value[at + '×'.len_utf8()..];
        let tail = tail.trim_start();
        let offset = value.len() - tail.len();
        let end = tail
            .bytes()
            .take_while(|c| c.is_ascii_digit() || matches!(c, b'%' | b'.'))
            .count();
        if end > 0 && tail[..end].bytes().any(|c| c.is_ascii_digit()) {
            spans.push((start, offset + end));
        }
    }
    spans.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in spans {
        if let Some(previous) = merged.last_mut() {
            if start <= previous.1 {
                previous.1 = previous.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    let mut result = String::new();
    let mut previous = 0;
    for (start, end) in merged {
        result.push_str(&value[previous..start]);
        result.push('\u{2066}');
        result.push_str(&value[start..end]);
        result.push('\u{2069}');
        previous = end;
    }
    result.push_str(&value[previous..]);
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rtl_measurements_preserve_number_unit_and_dimension_order() {
        assert_eq!(
            paragraph("הורדה: %1 KB/s".into(), true),
            "\u{200f}הורדה: \u{2066}%1 KB/s\u{2069}"
        );
        assert_eq!(
            paragraph("צג: 1024 × 768, 60.00 Hz".into(), true),
            "\u{200f}צג: \u{2066}1024 × 768\u{2069}, \u{2066}60.00 Hz\u{2069}"
        );
        assert_eq!(
            paragraph("Download: 53.75 KB/s".into(), false),
            "Download: 53.75 KB/s"
        );
        assert_eq!(
            paragraph("53.75 KB/s".into(), true),
            "\u{2066}53.75 KB/s\u{2069}"
        );
    }
    #[test]
    fn rtl_templates_leave_placeholder_data_unchanged() {
        let messages = BTreeMap::from([(
            "Connected to %1".into(),
            paragraph("מחובר אל %1".into(), true).into(),
        )]);
        assert_eq!(
            translated(&messages, "Connected to 53ms.example.com"),
            Some("\u{200f}מחובר אל 53ms.example.com".into())
        );
    }
    #[test]
    fn formatted_statuses_keep_technical_values_and_match_the_entire_message() {
        let messages = BTreeMap::from([
            ("Connected to %1".into(), "מחובר אל %1".into()),
            (
                "Display %1 resolution: %2 × %3".into(),
                "Auflösung von Bildschirm %1: %2 × %3".into(),
            ),
        ]);
        assert_eq!(
            translated(&messages, "Connected to pc.example"),
            Some("מחובר אל pc.example".into())
        );
        assert_eq!(
            translated(&messages, "Display DP-1 resolution: 1920 × 1080"),
            Some("Auflösung von Bildschirm DP-1: 1920 × 1080".into())
        );
        assert_eq!(
            translated(&messages, "Other text Connected to pc.example"),
            None
        );
        assert_eq!(
            translated(&messages, "ERRINFO_SERVER_DENIED_CONNECTION"),
            None
        );
    }
    #[test]
    fn specific_templates_win_and_nonmatching_unicode_never_slices_a_character() {
        let messages = BTreeMap::from([
            ("%1: %2 × %3".into(), "%1: %2 × %3".into()),
            ("Desktop: %1 × %2".into(), "שולחן עבודה: %1 × %2".into()),
            ("Connected to %1".into(), "מחובר אל %1".into()),
        ]);
        assert_eq!(
            translated(&messages, "Desktop: 1920 × 1080"),
            Some("שולחן עבודה: 1920 × 1080".into())
        );
        for text in ["é", "🙂", "接続", "שולחן", "x🦀ms"] {
            let _ = translated(&messages, text);
        }
    }
    #[test]
    fn latin_protocol_names_do_not_change_the_rtl_paragraph_direction() {
        assert_eq!(
            paragraph("TLS בודק את הסיסמה".into(), true),
            "\u{200f}TLS בודק את הסיסמה"
        );
        assert_eq!(paragraph("TLS".into(), true), "TLS");
        assert_eq!(
            paragraph("TLS checks the password".into(), false),
            "TLS checks the password"
        );
    }
    #[test]
    fn monitor_fallback_translates_both_lines_in_every_catalog() {
        let directory =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("translations/catalogs");
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.file_name().unwrap().to_string_lossy().starts_with('.')
                || path.extension().is_none_or(|extension| extension != "json")
            {
                continue;
            }
            let bytes = std::fs::read(&path).unwrap();
            let J::Object(messages) =
                J::parse(&bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
            else {
                panic!("invalid catalog: {}", path.display());
            };
            let error = "Invalid monitor coordinates.";
            let fallback = "Using the primary monitor.";
            let source = format!("{error}\n{fallback}");
            let expected = format!("{}\n{}", messages[error].str(), messages[fallback].str());
            assert_eq!(
                translated(&messages, &source),
                Some(expected),
                "{}",
                path.display()
            );
            if path.file_stem().unwrap() != "en" {
                assert_ne!(messages[error].str(), error, "{}", path.display());
                assert_ne!(messages[fallback].str(), fallback, "{}", path.display());
            }
        }
    }
    #[test]
    fn placeholder_like_host_data_is_never_interpreted_as_translation_markup() {
        assert_eq!(
            format_translation("%2: %1 (%2)", &["pc-%2".into(), "user-%1".into()]),
            "user-%1: pc-%2 (user-%1)"
        );
    }
}
