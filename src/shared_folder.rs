//! A human-readable redirection label, separate from the legacy DOS alias.
use std::path::Path;
pub fn label(folder: &Path) -> String {
    let leaf = folder.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let leaf: String = leaf
        .chars()
        .take(180)
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*,".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let leaf = leaf.trim().trim_end_matches('.');
    if leaf.is_empty() {
        "FNRDP Shared Folder".into()
    } else {
        format!("FNRDP - {leaf}")
    }
}
/// Drive v1 announcements use the full UTF-8/ANSI name in DeviceData; clients
/// advertising a Unicode name have UTF-16 data. Never turn a label into a path.
pub fn announced(dos: &[u8], data: &[u8]) -> String {
    let full = if data.len() <= 4096
        && data.len() >= 4
        && data.len() % 2 == 0
        && data[1] == 0
        && data.ends_with(&[0, 0])
    {
        String::from_utf16(
            &data
                .chunks_exact(2)
                .map(|v| u16::from_le_bytes([v[0], v[1]]))
                .take_while(|v| *v != 0)
                .collect::<Vec<_>>(),
        )
        .ok()
    } else if data.len() <= 4096 {
        data.strip_suffix(&[0])
            .and_then(|v| std::str::from_utf8(v).ok())
            .map(str::to_owned)
    } else {
        None
    };
    let valid = |s: &str| {
        !s.is_empty()
            && s.len() <= 768
            && s != "."
            && s != ".."
            && !s
                .chars()
                .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
    };
    if let Some(name) = full.filter(|s| valid(s)) {
        return name;
    }
    String::from_utf8_lossy(dos)
        .trim_end_matches('\0')
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn friendly_names_preserve_spaces_and_unicode_without_path_injection() {
        assert_eq!(label(Path::new("/home/user/My Files")), "FNRDP - My Files");
        assert_eq!(label(Path::new("/home/user/מסמכים")), "FNRDP - מסמכים");
        assert_eq!(label(Path::new("/")), "FNRDP Shared Folder");
        assert_eq!(label(Path::new("/tmp/a,b\n")), "FNRDP - a_b_");
        assert_eq!(
            announced(b"FNRDP\0\0\0", b"FNRDP - My Files\0"),
            "FNRDP - My Files"
        );
        let unicode: Vec<u8> = "FNRDP - מסמכים\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(announced(b"FNRDP\0\0\0", &unicode), "FNRDP - מסמכים");
        for bad in [
            b"../secret\0".as_slice(),
            b"bad\\folder\0",
            b"bad\nfolder\0",
            b"..\0",
        ] {
            assert_eq!(announced(b"FNRDP\0\0\0", bad), "FNRDP");
        }
    }
}
