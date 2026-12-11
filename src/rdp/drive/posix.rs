//! Native filesystem semantics, only within the explicitly redirected directory.
use crate::json::J;
use std::{
    ffi::{CString, c_char},
    fs,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt, symlink},
    },
    path::{Component, Path, PathBuf},
};
unsafe extern "C" {
    fn getuid() -> u32;
    fn getgid() -> u32;
}
fn err(e: std::io::Error) -> i32 {
    e.raw_os_error().unwrap_or(5)
}
pub(super) fn path(root: &Path, name: &str, follow: bool) -> Result<PathBuf, i32> {
    if name.len() > 32000 || name.contains('\0') {
        return Err(22);
    }
    let relative = Path::new(name.trim_start_matches('/'));
    if relative
        .components()
        .any(|v| !matches!(v, Component::Normal(_)))
    {
        return Err(13);
    }
    let candidate = root.join(relative);
    if candidate == root {
        return Ok(candidate);
    }
    let parent = fs::canonicalize(candidate.parent().ok_or(22)?).map_err(err)?;
    if !parent.starts_with(root) {
        return Err(13);
    }
    let candidate = parent.join(candidate.file_name().ok_or(22)?);
    if follow && fs::symlink_metadata(&candidate).is_ok() {
        let resolved = fs::canonicalize(&candidate).map_err(err)?;
        if !resolved.starts_with(root) {
            return Err(13);
        }
        Ok(resolved)
    } else {
        Ok(candidate)
    }
}
fn string(p: &Path) -> Result<CString, i32> {
    CString::new(p.as_os_str().as_bytes()).map_err(|_| 22)
}
pub fn hex(bytes: &[u8]) -> String {
    const H: &[u8] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(H[(b >> 4) as usize] as char);
        s.push(H[(b & 15) as usize] as char);
    }
    s
}
pub fn unhex(s: &str) -> Result<Vec<u8>, i32> {
    if s.len() > 131072 || s.len() % 2 != 0 {
        return Err(22);
    }
    s.as_bytes()
        .chunks_exact(2)
        .map(|v| {
            Ok((v[0] as char).to_digit(16).ok_or(22)? as u8 * 16
                + (v[1] as char).to_digit(16).ok_or(22)? as u8)
        })
        .collect()
}
pub fn execute(root: &Path, r: &J) -> Result<J, i32> {
    let op = r["op"].str();
    if op == "capabilities" {
        return Ok(J::obj([("fnrdp-posix", 1.into())]));
    }
    let p = path(
        root,
        r["path"].str(),
        matches!(op, "chmod" | "chown" | "times"),
    )?;
    match op {
        "stat" => {
            let m = fs::symlink_metadata(p).map_err(err)?;
            Ok(J::obj([
                ("size", m.len().to_string().into()),
                ("mode", (m.mode() as i64).into()),
                ("uid", (m.uid() as i64).into()),
                ("gid", (m.gid() as i64).into()),
                ("owner", (m.uid() == unsafe { getuid() }).into()),
                ("own_group", (m.gid() == unsafe { getgid() }).into()),
                ("inode", m.ino().to_string().into()),
                ("nlink", m.nlink().to_string().into()),
                ("mtime", m.mtime().into()),
                ("mtime_ns", m.mtime_nsec().into()),
                ("atime", m.atime().into()),
                ("atime_ns", m.atime_nsec().into()),
                ("ctime", m.ctime().into()),
                ("ctime_ns", m.ctime_nsec().into()),
                ("directory", m.is_dir().into()),
                ("readonly", m.permissions().readonly().into()),
            ]))
        }
        "chmod" => {
            fs::set_permissions(
                p,
                fs::Permissions::from_mode(r["mode"].int() as u32 & 0o7777),
            )
            .map_err(err)?;
            Ok(J::Null)
        }
        "times" => {
            unsafe extern "C" {
                fn utimensat(
                    dir: i32,
                    path: *const c_char,
                    times: *const super::HostTimespec,
                    flags: i32,
                ) -> i32;
            }
            let time = |key: &str, ns: &str| -> Result<super::HostTimespec, i32> {
                let n = r[ns].int();
                if !(0..1_000_000_000).contains(&n) && n != 1073741822 && n != 1073741823 {
                    return Err(22);
                }
                Ok(super::HostTimespec {
                    tv_sec: r[key].int(),
                    tv_nsec: n,
                })
            };
            let times = [time("atime", "atime_ns")?, time("mtime", "mtime_ns")?];
            let p = string(&p)?;
            if unsafe { utimensat(-100, p.as_ptr(), times.as_ptr(), 0) } != 0 {
                return Err(err(std::io::Error::last_os_error()));
            }
            Ok(J::Null)
        }
        "chown" => {
            unsafe extern "C" {
                fn getuid() -> u32;
                fn getgid() -> u32;
            }
            let uid = if r["uid"].int() < 0 {
                None
            } else if r["own_uid"].bool() {
                Some(unsafe { getuid() })
            } else {
                Some(r["uid"].int() as u32)
            };
            let gid = if r["gid"].int() < 0 {
                None
            } else if r["own_gid"].bool() {
                Some(unsafe { getgid() })
            } else {
                Some(r["gid"].int() as u32)
            };
            std::os::unix::fs::chown(p, uid, gid).map_err(err)?;
            Ok(J::Null)
        }
        "readlink" => Ok(fs::read_link(p).map_err(err)?.to_str().ok_or(84)?.into()),
        "symlink" => {
            let target = Path::new(r["target"].str());
            if target.is_absolute() || target.as_os_str().as_bytes().contains(&0) {
                return Err(13);
            }
            let mut resolved = p.parent().ok_or(22)?.to_path_buf();
            for c in target.components() {
                match c {
                    Component::Normal(v) => resolved.push(v),
                    Component::CurDir => {}
                    Component::ParentDir => {
                        if resolved == root {
                            return Err(13);
                        }
                        resolved.pop();
                    }
                    _ => return Err(13),
                }
            }
            if !resolved.starts_with(root) {
                return Err(13);
            }
            symlink(target, p).map_err(err)?;
            Ok(J::Null)
        }
        "link" => {
            let old = path(root, r["oldpath"].str(), false)?;
            fs::hard_link(old, p).map_err(err)?;
            Ok(J::Null)
        }
        "getxattr" | "listxattr" | "setxattr" | "removexattr" => {
            unsafe extern "C" {
                fn lgetxattr(p: *const c_char, n: *const c_char, v: *mut u8, size: usize) -> isize;
                fn llistxattr(p: *const c_char, v: *mut u8, size: usize) -> isize;
                fn lsetxattr(
                    p: *const c_char,
                    n: *const c_char,
                    v: *const u8,
                    size: usize,
                    flags: i32,
                ) -> i32;
                fn lremovexattr(p: *const c_char, n: *const c_char) -> i32;
            }
            let p = string(&p)?;
            let name = CString::new(r["name"].str()).map_err(|_| 22)?;
            if op == "setxattr" {
                let data = unhex(r["data"].str())?;
                if unsafe {
                    lsetxattr(
                        p.as_ptr(),
                        name.as_ptr(),
                        data.as_ptr(),
                        data.len(),
                        r["flags"].int() as i32,
                    )
                } != 0
                {
                    return Err(err(std::io::Error::last_os_error()));
                }
                return Ok(J::Null);
            }
            if op == "removexattr" {
                if unsafe { lremovexattr(p.as_ptr(), name.as_ptr()) } != 0 {
                    return Err(err(std::io::Error::last_os_error()));
                }
                return Ok(J::Null);
            }
            let mut b = vec![0; 65536];
            let n = unsafe {
                if op == "getxattr" {
                    lgetxattr(p.as_ptr(), name.as_ptr(), b.as_mut_ptr(), b.len())
                } else {
                    llistxattr(p.as_ptr(), b.as_mut_ptr(), b.len())
                }
            };
            if n < 0 {
                return Err(err(std::io::Error::last_os_error()));
            }
            b.truncate(n as usize);
            Ok(hex(&b).into())
        }
        _ => Err(95),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths_cannot_escape_and_links_preserve_identity() {
        let root = std::env::temp_dir().join(format!(
            "fnrdp-posix-{}",
            crate::crypto::hex(&crate::crypto::random::<8>().unwrap())
        ));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("a"), b"data").unwrap();
        let r = |op: &str, p: &str| J::obj([("op", op.into()), ("path", p.into())]);
        let mut link = r("link", "/b");
        if let J::Object(ref mut m) = link {
            m.insert("oldpath".into(), "/a".into());
        }
        execute(&root, &link).unwrap();
        assert_eq!(
            fs::metadata(root.join("a")).unwrap().ino(),
            fs::metadata(root.join("b")).unwrap().ino()
        );
        assert!(path(&root, "/../etc", true).is_err());
        symlink("/etc", root.join("outside")).unwrap();
        assert!(path(&root, "/outside/passwd", true).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
