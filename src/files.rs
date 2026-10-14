//! File clipboard validation and aliases. FreeRDP owns the streaming transport.
use crate::{crypto, json::J};
use std::collections::BTreeSet;
use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
pub const MAX_ENTRIES: usize = 10_000;
pub const MAX_DESCRIPTORS: usize = 8 * 1024 * 1024;
pub fn valid_relative(name: &str) -> bool {
    !name.is_empty()
        && name.encode_utf16().count() < 260
        && !name.contains(['/', ':'])
        && name
            .split('\\')
            .all(|p| !p.is_empty() && p != "." && p != ".." && p.chars().all(|c| c >= ' '))
}
pub fn incoming_uris(base: &Path, names: &[String]) -> Vec<String> {
    if !base.is_absolute()
        || names.is_empty()
        || names.len() > MAX_ENTRIES
        || names.iter().any(|name| !valid_relative(name))
    {
        return vec![];
    }
    let mut top = BTreeSet::new();
    names
        .iter()
        .filter_map(|name| {
            let name = name.split('\\').next()?;
            top.insert(name.to_owned())
                .then(|| crate::launch::file_url(&base.join(name)))
        })
        .collect()
}
pub fn local_uris(urls: &J, recursive: bool) -> Result<String, String> {
    if urls.arr().is_empty() || urls.arr().len() > MAX_ENTRIES {
        return Err("Invalid file clipboard size.".into());
    }
    let mut result = String::new();
    let mut names = BTreeSet::new();
    let mut count = urls.arr().len();
    for url in urls.arr() {
        let path = Path::new(url["path"].str());
        let authority = url["authority"].str();
        if !url["local"].bool()
            || (!authority.is_empty() && authority != "localhost")
            || !path.is_absolute()
        {
            return Err("Only local files can be copied.".into());
        }
        let metadata = fs::metadata(path).map_err(|_| "The copied file is not accessible.")?;
        let own = fs::symlink_metadata(path).map_err(|_| "The copied file is not accessible.")?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("Invalid file name.")?;
        if !valid_relative(name)
            || name.contains('\\')
            || !names.insert(name.to_lowercase())
            || (!metadata.is_file() && !metadata.is_dir())
            || (metadata.is_dir() && own.is_symlink())
        {
            return Err("Unsupported or duplicate file clipboard entry.".into());
        }
        if recursive && metadata.is_dir() {
            let mut pending = vec![(path.to_path_buf(), name.to_owned())];
            while let Some((directory, prefix)) = pending.pop() {
                for item in
                    fs::read_dir(directory).map_err(|_| "Could not enumerate the copied folder.")?
                {
                    let item = item.map_err(|_| "Could not enumerate the copied folder.")?;
                    count += 1;
                    if count > MAX_ENTRIES {
                        return Err("The copied folder contains too many files.".into());
                    }
                    let path = item.path();
                    let own = fs::symlink_metadata(&path)
                        .map_err(|_| "A copied file is not accessible.")?;
                    let metadata =
                        fs::metadata(&path).map_err(|_| "A copied file is not accessible.")?;
                    let name = item.file_name();
                    let name = name.to_str().ok_or("Invalid copied file name.")?;
                    let relative = format!("{prefix}\\{name}");
                    if name.contains('\\')
                        || !valid_relative(&relative)
                        || (metadata.is_dir() && own.is_symlink())
                        || (!metadata.is_dir() && !metadata.is_file())
                    {
                        return Err("Unsupported file in copied folder.".into());
                    }
                    if metadata.is_dir() {
                        pending.push((path, relative));
                    }
                }
            }
        }
        result.push_str(url["uri"].str());
        result.push_str("\r\n");
        if result.len() > MAX_DESCRIPTORS {
            return Err("The file clipboard metadata is too large.".into());
        }
    }
    Ok(result)
}
#[derive(Default)]
pub struct Aliases {
    paths: Vec<PrivateDirectory>,
}
impl Aliases {
    pub fn create(&mut self, base: &Path, runtime: &Path) -> Result<String, String> {
        if !base.is_absolute() || !base.is_dir() {
            return Err("Invalid runtime clipboard path.".into());
        }
        let dir = PrivateDirectory::create(runtime)?;
        let alias = dir.0.join("FNRDP");
        symlink(base, &alias).map_err(|e| e.to_string())?;
        self.paths.push(dir);
        Ok(alias.to_string_lossy().into_owned())
    }
}

struct PrivateDirectory(PathBuf);
impl PrivateDirectory {
    fn create(preferred: &Path) -> Result<Self, String> {
        let temporary = std::env::temp_dir();
        for parent in [preferred, temporary.as_path()] {
            if !parent.is_absolute() || !parent.is_dir() {
                continue;
            }
            let path = parent.join(format!(
                "fnrdp-clipboard-{}-{}",
                std::process::id(),
                crypto::hex(&crypto::random::<8>()?)
            ));
            // Set private permissions atomically, including the /tmp fallback.
            if fs::DirBuilder::new().mode(0o700).create(&path).is_ok() {
                return Ok(Self(path));
            }
        }
        Err("Could not create the temporary clipboard folder.".into())
    }
}
impl Drop for PrivateDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Keep bounded, private file-descriptor aliases as a second path. Open handles
// survive a source rename/delete; contents still stream on demand, even for
// huge files. Retain older generations until disconnect for in-progress pastes.
#[derive(Default)]
pub struct Staging {
    generations: Vec<(PrivateDirectory, Vec<fs::File>)>,
    entries: usize,
    handles: usize,
    current: Option<J>,
}
#[derive(Default)]
pub struct Images {
    folders: Vec<PrivateDirectory>,
    bytes: usize,
}
impl Images {
    pub fn stage(&mut self, png: &[u8], runtime: &Path) -> Result<J, String> {
        use std::io::Write;
        if !png.starts_with(b"\x89PNG\r\n\x1a\n")
            || png.len() > crate::clipboard::MAX_IMAGE.saturating_sub(self.bytes)
            || self.folders.len() >= 128
        {
            return Err("Temporary image clipboard limit reached.".into());
        }
        let folder = PrivateDirectory::create(runtime)?;
        let image = folder.0.join("FNRDP clipboard image.png");
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&image)
            .and_then(|mut f| f.write_all(png))
            .map_err(|e| e.to_string())?;
        self.bytes += png.len();
        self.folders.push(folder);
        Ok(J::Array(vec![J::obj([
            ("path", image.to_string_lossy().into_owned().into()),
            ("uri", crate::launch::file_url(&image).into()),
            ("local", true.into()),
            ("authority", "".into()),
        ])]))
    }
}
impl Staging {
    const MAX_HANDLES: usize = 512;
    const MAX_STAGED_ENTRIES: usize = 2048;
    pub fn prepare(&mut self, urls: &J, runtime: &Path) {
        self.current = None;
        if self.generations.len() >= 128 || local_uris(urls, true).is_err() {
            return;
        }
        if let Ok((directory, handles, entries, aliases)) = self.stage(urls, runtime) {
            self.handles += handles.len();
            self.entries += entries;
            self.generations.push((directory, handles));
            self.current = Some(aliases);
        }
    }
    fn stage(
        &self,
        urls: &J,
        runtime: &Path,
    ) -> Result<(PrivateDirectory, Vec<fs::File>, usize, J), String> {
        let directory = PrivateDirectory::create(runtime)?;
        let mut handles = Vec::new();
        let mut entries = 0;
        let mut aliases = Vec::new();
        let mut pending = Vec::new();
        for url in urls.arr() {
            let source = Path::new(url["path"].str());
            let target = directory
                .0
                .join(source.file_name().ok_or("Invalid file name.")?);
            aliases.push(J::obj([
                ("path", target.to_string_lossy().into_owned().into()),
                ("uri", crate::launch::file_url(&target).into()),
                ("local", true.into()),
                ("authority", "".into()),
            ]));
            pending.push((source.to_path_buf(), target));
        }
        while let Some((source, target)) = pending.pop() {
            entries += 1;
            if self.entries + entries > Self::MAX_STAGED_ENTRIES {
                return Err("Temporary clipboard entry limit reached.".into());
            }
            let metadata = fs::metadata(&source).map_err(|e| e.to_string())?;
            if metadata.is_dir() {
                if fs::symlink_metadata(&source)
                    .map_err(|e| e.to_string())?
                    .is_symlink()
                {
                    return Err("Folder links cannot be copied.".into());
                }
                fs::DirBuilder::new()
                    .mode(0o700)
                    .create(&target)
                    .map_err(|e| e.to_string())?;
                for child in fs::read_dir(&source).map_err(|e| e.to_string())? {
                    let child = child.map_err(|e| e.to_string())?;
                    pending.push((child.path(), target.join(child.file_name())));
                    if pending.len() > Self::MAX_STAGED_ENTRIES {
                        return Err("Temporary clipboard entry limit reached.".into());
                    }
                }
            } else if metadata.is_file() {
                if self.handles + handles.len() >= Self::MAX_HANDLES {
                    return Err("Temporary clipboard file limit reached.".into());
                }
                let handle = fs::File::open(&source).map_err(|e| e.to_string())?;
                symlink(format!("/proc/self/fd/{}", handle.as_raw_fd()), &target)
                    .map_err(|e| e.to_string())?;
                handles.push(handle);
            } else {
                return Err("Unsupported clipboard file.".into());
            }
        }
        Ok((directory, handles, entries, J::Array(aliases)))
    }
    pub fn uris(&self) -> Option<String> {
        self.current
            .as_ref()
            .and_then(|urls| local_uris(urls, true).ok())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    fn entry(path: &Path) -> J {
        J::Array(vec![J::obj([
            ("path", path.to_string_lossy().into_owned().into()),
            ("uri", crate::launch::file_url(path).into()),
            ("local", true.into()),
            ("authority", "".into()),
        ])])
    }
    #[test]
    fn fallback_preserves_deleted_files_and_old_clipboard_generations() {
        let root = PrivateDirectory::create(Path::new("")).unwrap();
        let source = root.0.join("folder");
        fs::create_dir(&source).unwrap();
        let file = source.join("café # test.txt");
        fs::write(&file, "FNRDP test\n").unwrap();
        let mut staged = Staging::default();
        staged.prepare(&entry(&source), Path::new("/nonexistent-fnrdp-runtime"));
        let current = staged.current.clone().unwrap();
        let alias = PathBuf::from(current.arr()[0]["path"].str());
        let private = alias.parent().unwrap().to_path_buf();
        assert_eq!(
            fs::metadata(&private).unwrap().permissions().mode() & 0o777,
            0o700
        );
        fs::remove_dir_all(&source).unwrap();
        assert!(local_uris(&entry(&source), true).is_err());
        assert!(staged.uris().unwrap().contains("file://"));
        assert_eq!(
            fs::read_to_string(alias.join("café # test.txt")).unwrap(),
            "FNRDP test\n"
        );
        staged.prepare(&J::Array(vec![]), Path::new(""));
        assert!(staged.uris().is_none());
        assert!(alias.join("café # test.txt").is_file());
        drop(staged);
        assert!(!private.exists());
    }
    #[test]
    fn staging_does_not_preload_large_files_and_is_bounded() {
        let root = PrivateDirectory::create(Path::new("")).unwrap();
        let file = root.0.join("large.bin");
        fs::File::create(&file)
            .unwrap()
            .set_len(512 * 1024 * 1024)
            .unwrap();
        let mut staged = Staging::default();
        staged.prepare(&entry(&file), &root.0);
        assert_eq!(staged.handles, 1);
        let alias = Path::new(staged.current.as_ref().unwrap().arr()[0]["path"].str());
        assert!(fs::symlink_metadata(alias).unwrap().is_symlink());
        assert_eq!(fs::metadata(alias).unwrap().len(), 512 * 1024 * 1024);
        staged.handles = Staging::MAX_HANDLES;
        staged.prepare(&entry(&file), &root.0);
        assert!(staged.uris().is_none());
        assert!(local_uris(&entry(&file), true).is_ok());
    }
    #[test]
    fn incoming_alias_uses_private_temporary_fallback_and_never_deletes_source() {
        let root = PrivateDirectory::create(Path::new("")).unwrap();
        let source = root.0.join("stream");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("keep.txt"), "keep").unwrap();
        let unavailable = root.0.join("not-a-directory");
        fs::write(&unavailable, "file").unwrap();
        let mut aliases = Aliases::default();
        let alias = PathBuf::from(aliases.create(&source, &unavailable).unwrap());
        let private = alias.parent().unwrap().to_path_buf();
        assert_eq!(
            fs::metadata(&private).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(fs::read_to_string(alias.join("keep.txt")).unwrap(), "keep");
        drop(aliases);
        assert!(!private.exists());
        assert_eq!(fs::read_to_string(source.join("keep.txt")).unwrap(), "keep");
    }
    #[test]
    fn incoming_url_fallback_preserves_unicode_and_folders_without_traversal() {
        let base = Path::new("/tmp/FNRDP");
        let names = vec![
            "folder".into(),
            "folder\\child.txt".into(),
            "café # test.png".into(),
        ];
        assert_eq!(
            incoming_uris(base, &names),
            vec![
                "file:///tmp/FNRDP/folder",
                "file:///tmp/FNRDP/caf%C3%A9%20%23%20test.png"
            ]
        );
        assert!(incoming_uris(base, &["folder\\..\\outside".into()]).is_empty());
        assert!(incoming_uris(Path::new("relative"), &names).is_empty());
    }
    #[test]
    fn image_file_fallback_is_private_bounded_and_cleaned_on_disconnect() {
        let root = PrivateDirectory::create(Path::new("")).unwrap();
        let mut images = Images::default();
        assert!(images.stage(b"not a PNG", &root.0).is_err());
        let png = crate::rdp::Image::new(2, 2, &[255; 16]).encode(1);
        let entry = images.stage(&png, &root.0).unwrap();
        let path = PathBuf::from(entry.arr()[0]["path"].str());
        assert_eq!(fs::read(&path).unwrap(), png);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        images.bytes = crate::clipboard::MAX_IMAGE;
        assert!(images.stage(&png, &root.0).is_err());
        drop(images);
        assert!(!path.parent().unwrap().exists());
    }
    #[test]
    fn paths_limits_and_directory_links() {
        for good in ["note.txt", "folder\\child.txt", "café — שלום.txt"] {
            assert!(valid_relative(good));
        }
        for bad in [
            "",
            "..",
            "folder\\..\\file",
            "\\absolute",
            "C:\\file",
            "/absolute",
            "folder\\\\file",
            "bad\nfile",
        ] {
            assert!(!valid_relative(bad));
        }
        assert!(!valid_relative(&"a".repeat(260)));
        let root = std::env::temp_dir().join(format!(
            "fnrdp-files-{}-{}",
            std::process::id(),
            crypto::hex(&crypto::random::<8>().unwrap())
        ));
        fs::create_dir(&root).unwrap();
        let folder = root.join("folder");
        fs::create_dir(&folder).unwrap();
        let link = root.join("link");
        symlink(&folder, &link).unwrap();
        let entry = J::obj([
            ("path", link.to_string_lossy().into_owned().into()),
            ("local", true.into()),
            ("authority", "".into()),
            ("uri", "file:///test".into()),
        ]);
        assert!(local_uris(&J::Array(vec![entry]), true).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
