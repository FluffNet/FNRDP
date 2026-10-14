//! Clipboard protocol limits and text/bitmap format handling.
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
#[derive(Default)]
struct Publication {
    pending: Option<(String, String, Instant)>,
}
impl Publication {
    fn begin(&mut self, text: &str, previous: String) {
        self.pending = Some((
            text.into(),
            previous,
            Instant::now() + Duration::from_secs(1),
        ));
    }
    fn local(&mut self, text: &str, text_only: bool) -> bool {
        if let Some((expected, previous, deadline)) = &self.pending {
            if text_only && Instant::now() < *deadline && (text == expected || text == previous) {
                return true;
            }
        }
        self.pending = None;
        false
    }
    fn finish(
        &mut self,
        current: Option<String>,
        observed: &str,
        text_only: bool,
    ) -> Option<String> {
        let (expected, previous, deadline) = self.pending.take()?;
        // Require an observed Qt failure as well as unchanged Klipper history.
        // History alone is not a native clipboard-state probe (especially clear).
        // A different local value belongs to a newer copy and always wins.
        if Instant::now() < deadline
            && text_only
            && observed != expected
            && (observed == previous || observed.is_empty())
            && current.as_deref() == Some(previous.as_str())
            && previous != expected
        {
            Some(expected)
        } else {
            None
        }
    }
}
fn publication() -> &'static Mutex<Publication> {
    static STATE: OnceLock<Mutex<Publication>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(Publication::default()))
}
pub(crate) fn begin_publication(text: Option<&str>, text_only: bool) {
    let mut state = publication().lock().unwrap();
    state.pending = None;
    if let Some(text) = text.filter(|text| text_only && !text.is_empty()) {
        if let Some(previous) = crate::wallet::clipboard_text(None) {
            state.begin(text, previous);
        }
    }
}
pub(crate) fn local_publication(text: &str, text_only: bool) -> bool {
    publication().lock().unwrap().local(text, text_only)
}
pub(crate) fn clear_publication() {
    publication().lock().unwrap().pending = None;
}
pub(crate) fn publication_check(finish: bool, observed: &crate::json::J) -> bool {
    let mut state = publication().lock().unwrap();
    if !finish {
        return state.pending.is_some();
    }
    if state.pending.is_none() {
        return false;
    }
    if let Some(text) = state.finish(
        crate::wallet::clipboard_text(None),
        observed["text"].str(),
        observed.has("text") && observed["files"].arr().is_empty() && observed["height"].int() <= 0,
    ) {
        let repaired = crate::wallet::clipboard_text(Some(&text)).is_some();
        if std::env::var_os("FNRDP_TRACE").is_some() {
            eprintln!("Rust clipboard: native publication failed; KDE fallback {repaired}");
        }
        return repaired;
    }
    false
}
pub const MAX_IMAGE: usize = 64 * 1024 * 1024;
pub const FILE_KIND: i32 = 4;
/// The MIME origin marker is the normal guard. Clipboard managers may strip it;
/// only an exact text-only echo of the most recent remote delivery is suppressed.
#[derive(Default)]
pub struct TextEcho {
    delivered: Option<String>,
}
impl TextEcho {
    pub fn delivered(&mut self, text: Option<&str>, text_only: bool) {
        self.delivered = text.filter(|_| text_only).map(str::to_owned);
    }
    pub fn local(&mut self, text: &str, text_only: bool) -> bool {
        if text_only && self.delivered.as_deref() == Some(text) {
            return true;
        }
        self.delivered = None;
        false
    }
    pub fn clear(&mut self) {
        self.delivered = None;
    }
}
pub fn dimensions(width: i32, height: i32, storage: usize) -> bool {
    let h = height.unsigned_abs() as u64;
    width > 0
        && width <= 16384
        && h > 0
        && h <= 16384
        && (width as u64) * h * 4 <= MAX_IMAGE as u64
        && storage <= MAX_IMAGE
}
pub fn bitmap_file(dib: &[u8]) -> Option<Vec<u8>> {
    if dib.len() < 12 || dib.len() > MAX_IMAGE {
        return None;
    }
    let u32at =
        |p: usize| -> Option<u32> { Some(u32::from_le_bytes(dib.get(p..p + 4)?.try_into().ok()?)) };
    let u16at =
        |p: usize| -> Option<u16> { Some(u16::from_le_bytes(dib.get(p..p + 2)?.try_into().ok()?)) };
    let header = u32at(0)?;
    if ![12, 40, 52, 56, 108, 124].contains(&header) || header as usize > dib.len() {
        return None;
    }
    let core = header == 12;
    let bits = u16at(if core { 10 } else { 14 })?;
    if ![1, 4, 8, 16, 24, 32].contains(&bits) {
        return None;
    }
    let mut colors = if core { 0 } else { u32at(32)? };
    if colors == 0 && bits <= 8 {
        colors = 1 << bits;
    }
    if colors > 256 {
        return None;
    }
    let compression = if core { 0 } else { u32at(16)? };
    let masks = if header == 40 {
        match compression {
            3 => 12,
            6 => 16,
            _ => 0,
        }
    } else {
        0
    };
    let offset = header as usize + masks + colors as usize * if core { 3 } else { 4 };
    if offset > dib.len() {
        return None;
    }
    let mut bytes = vec![0u8; 14];
    bytes[..2].copy_from_slice(b"BM");
    bytes[2..6].copy_from_slice(&((14 + dib.len()) as u32).to_le_bytes());
    bytes[10..14].copy_from_slice(&((14 + offset) as u32).to_le_bytes());
    bytes.extend_from_slice(dib);
    Some(bytes)
}
pub fn encode_text(text: &str) -> Vec<u8> {
    if text.encode_utf16().count() > 8 * 1024 * 1024 {
        return Vec::new();
    }
    let text = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n");
    let mut bytes = Vec::with_capacity(text.len() * 2 + 2);
    for ch in text.encode_utf16() {
        bytes.extend(ch.to_le_bytes());
    }
    bytes.extend([0, 0]);
    bytes
}
pub fn decode_text(bytes: &[u8]) -> Option<String> {
    if bytes.len() > 16 * 1024 * 1024 || bytes.len() % 2 != 0 {
        return None;
    }
    let mut chars = Vec::new();
    for pair in bytes.chunks_exact(2) {
        let ch = u16::from_le_bytes([pair[0], pair[1]]);
        if ch == 0 {
            break;
        }
        chars.push(ch);
    }
    String::from_utf16(&chars)
        .ok()
        .map(|s| s.replace("\r\n", "\n"))
}
#[derive(Default)]
pub struct Clipboard {
    generation: u64,
    pending: Option<(u64, i32)>,
    downloads: VecDeque<(u32, i32)>,
    announcements: VecDeque<(u64, Option<(i32, i32)>)>,
    has_image: bool,
    has_text: bool,
    has_files: bool,
    drop: Option<(i32, i32)>,
}
impl Clipboard {
    pub fn local(&mut self, drop: Option<(i32, i32)>) {
        self.generation = self.generation.wrapping_add(1);
        self.downloads.clear();
        self.has_image = false;
        self.has_text = false;
        self.has_files = false;
        self.drop = drop;
    }
    pub fn remote(&mut self, formats: &[(u32, i32)], receive_files: bool) {
        self.local(None);
        if let Some(f) = formats
            .iter()
            .find(|(_, kind)| *kind == FILE_KIND && receive_files)
        {
            self.downloads.push_back(*f);
        } else {
            self.downloads.extend(
                formats
                    .iter()
                    .copied()
                    .filter(|(_, kind)| *kind != FILE_KIND),
            );
        }
    }
    pub fn request(&mut self) -> Option<(u32, i32)> {
        if self.pending.is_some() {
            return None;
        }
        while let Some((id, kind)) = self.downloads.pop_front() {
            if kind > 0 && kind < FILE_KIND && self.has_image {
                continue;
            }
            self.pending = Some((self.generation, kind));
            return Some((id, kind));
        }
        None
    }
    pub fn response(&mut self) -> Option<i32> {
        let (generation, kind) = self.pending.take()?;
        if generation == self.generation {
            Some(kind)
        } else {
            None
        }
    }
    pub fn received(&mut self, kind: i32, success: bool) {
        if success {
            match kind {
                0 => self.has_text = true,
                FILE_KIND => self.has_files = true,
                _ => self.has_image = true,
            }
        }
    }
    pub fn complete(&mut self) -> bool {
        if self.pending.is_none()
            && self.downloads.is_empty()
            && (self.has_image || self.has_text || self.has_files)
        {
            self.has_image = false;
            self.has_text = false;
            self.has_files = false;
            true
        } else {
            false
        }
    }
    pub fn announce(&mut self) {
        self.announcements
            .push_back((self.generation, self.drop.take()));
    }
    pub fn announce_failed(&mut self) {
        self.announcements.pop_back();
    }
    pub fn current_ack_failed(&self, ok: bool) -> bool {
        !ok && self
            .announcements
            .front()
            .is_some_and(|(generation, _)| *generation == self.generation)
    }
    pub fn acknowledge(&mut self, ok: bool) -> Option<(i32, i32)> {
        let (generation, point) = self.announcements.pop_front()?;
        if ok && generation == self.generation {
            point
        } else {
            None
        }
    }
    pub fn disconnect(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            ..Self::default()
        };
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn publication_fallback_requires_failure_and_preserves_newer_local_copy() {
        let mut p = Publication::default();
        p.begin("remote 🐾", "old local".into());
        assert!(p.local("old local", true));
        assert_eq!(
            p.finish(Some("old local".into()), "old local", true),
            Some("remote 🐾".into())
        );
        assert_eq!(p.finish(Some("old local".into()), "old local", true), None);
        p.begin("remote", "old".into());
        assert_eq!(p.finish(Some("remote".into()), "remote", true), None);
        p.begin("remote", "old".into());
        assert_eq!(p.finish(Some("old".into()), "remote", true), None);
        p.begin("remote", "old".into());
        assert_eq!(p.finish(Some("old".into()), "old", false), None);
        p.begin("remote", "old".into());
        assert!(!p.local("new user copy", true));
        assert_eq!(p.finish(Some("old".into()), "old", true), None);
        p.begin("remote", "old".into());
        assert_eq!(
            p.finish(Some("different native owner".into()), "old", true),
            None
        );
        p.begin("remote", "old".into());
        assert_eq!(p.finish(None, "old", true), None);
        p.begin("remote", "old".into());
        assert!(!p.local("old", false));
        assert_eq!(p.finish(Some("old".into()), "old", true), None);
        p.begin("remote", "old".into());
        p.pending.as_mut().unwrap().2 = Instant::now() - Duration::from_secs(1);
        assert_eq!(p.finish(Some("old".into()), "old", true), None);
    }
    #[test]
    fn marker_loss_does_not_echo_remote_text_or_hide_local_changes() {
        let mut echo = TextEcho::default();
        echo.delivered(Some("café שלום 🐾\n"), true);
        assert!(echo.local("café שלום 🐾\n", true));
        assert!(echo.local("café שלום 🐾\n", true));
        assert!(!echo.local("new local copy", true));
        assert!(!echo.local("café שלום 🐾\n", true));
        echo.delivered(Some("text with image"), false);
        assert!(!echo.local("text with image", true));
        echo.delivered(Some(""), true);
        assert!(echo.local("", true));
        assert!(!echo.local("", false));
        echo.delivered(Some("old connection"), true);
        echo.clear();
        assert!(!echo.local("old connection", true));
    }
    #[test]
    fn obsolete_replies_and_drop_acks_are_ignored() {
        let mut c = Clipboard::default();
        c.remote(&[(13, 0)], false);
        assert_eq!(c.request(), Some((13, 0)));
        c.local(Some((30, 40)));
        c.announce();
        assert!(!c.current_ack_failed(true));
        assert_eq!(c.response(), None);
        assert_eq!(c.acknowledge(true), Some((30, 40)));
        c.local(Some((2, 3)));
        c.announce();
        c.remote(&[(13, 0)], false);
        assert!(!c.current_ack_failed(false));
        assert_eq!(c.acknowledge(true), None);
        assert_eq!(c.request(), Some((13, 0)));
        assert_eq!(c.response(), Some(0));
        c.received(0, true);
        assert!(c.complete());
        assert!(!c.complete());
        c.local(None);
        c.announce();
        assert!(c.current_ack_failed(false));
        assert_eq!(c.acknowledge(false), None);
        assert!(!c.current_ack_failed(false));
    }
    #[test]
    fn png_fallback_serialization_and_text() {
        let mut c = Clipboard::default();
        c.remote(&[(0xc000, 1), (8, 2), (17, 3), (13, 0)], false);
        assert_eq!(c.request(), Some((0xc000, 1)));
        assert_eq!(c.request(), None);
        c.response();
        c.received(1, true);
        assert_eq!(c.request(), Some((13, 0)));
        let text = "Hello 🐱\r\nשלום\n";
        assert_eq!(decode_text(&encode_text(text)).unwrap(), "Hello 🐱\nשלום\n");
        assert!(decode_text(&[0, 0xd8]).is_none());
        assert!(!dimensions(8192, 2049, 1));
        assert!(bitmap_file(&[0; 12]).is_none());
    }
}
