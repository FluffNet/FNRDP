//! Session-owned Dolphin sidebar entries through the system KDE Places model.
use std::ffi::{CStr, CString, c_char, c_int, c_void};

#[repr(C)]
pub(crate) struct PlacesApi {
    model: *mut c_void,
    count: unsafe extern "C" fn(*mut c_void) -> c_int,
    url: unsafe extern "C" fn(*mut c_void, c_int) -> *const c_char,
    add: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, *const c_char),
    remove: unsafe extern "C" fn(*mut c_void, c_int),
    group: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
}

fn valid_url(url: &str) -> bool {
    url.strip_prefix("remote:/fnrdp-client-folders-")
        .is_some_and(|token| token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn plan(urls: &[String], operation: &str, url: &str) -> Result<(bool, Vec<usize>), String> {
    if !valid_url(url) || !matches!(operation, "add" | "remove") {
        return Err("Invalid client-folder sidebar request".into());
    }
    let matching = urls
        .iter()
        .enumerate()
        .filter_map(|(i, u)| (u == url).then_some(i))
        .collect::<Vec<_>>();
    // Only this connection's unpredictable, reserved URL belongs to us. Keep
    // all other locations, labels and ordering in KDE's own model untouched.
    Ok(if operation == "add" {
        (
            matching.is_empty(),
            matching.into_iter().skip(1).rev().collect(),
        )
    } else {
        (false, matching.into_iter().rev().collect())
    })
}

/// Private Qt adapter ABI: the model and callbacks remain valid for this call;
/// argv contains argc live NUL-terminated strings. URL buffers survive until
/// the next callback invocation and are copied before then.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn fnrdp_places_run(
    api: *const PlacesApi,
    argc: c_int,
    argv: *const *const c_char,
) -> c_int {
    let result = (|| {
        if api.is_null() || argv.is_null() || !(4..=128).contains(&argc) {
            return Err("Missing client-folder sidebar request".into());
        }
        let api = unsafe { &*api };
        let args = unsafe { std::slice::from_raw_parts(argv, argc as usize) }
            .iter()
            .map(|p| {
                if p.is_null() {
                    Err("Invalid sidebar argument")
                } else {
                    unsafe { CStr::from_ptr(*p) }
                        .to_str()
                        .map_err(|_| "Invalid sidebar argument")
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let index = args
            .iter()
            .position(|a| *a == "--folder-places")
            .ok_or("Missing sidebar operation")?;
        let operation = *args.get(index + 1).ok_or("Missing sidebar operation")?;
        let target = *args.get(index + 2).ok_or("Missing sidebar URL")?;
        let count = unsafe { (api.count)(api.model) };
        if !(0..=100_000).contains(&count) {
            return Err("Invalid Places model".into());
        }
        let urls = (0..count)
            .map(|row| {
                let url = unsafe { (api.url)(api.model, row) };
                if url.is_null() {
                    String::new()
                } else {
                    unsafe { CStr::from_ptr(url) }
                        .to_string_lossy()
                        .into_owned()
                }
            })
            .collect::<Vec<_>>();
        if operation == "check" && valid_url(target) {
            let matching = urls
                .iter()
                .enumerate()
                .filter(|(_, u)| *u == target)
                .collect::<Vec<_>>();
            return if matching.len() == 1
                && unsafe { (api.group)(api.model, matching[0].0 as c_int) } == 1
            {
                Ok(())
            } else {
                Err("FNRDP Shared Folder is missing from the Remote sidebar group".into())
            };
        }
        let (add, remove) = plan(&urls, operation, target)?;
        for row in remove {
            unsafe { (api.remove)(api.model, row as c_int) };
        }
        if add {
            let target = CString::new(target).map_err(|_| "Invalid sidebar URL")?;
            let label = args
                .get(index + 3)
                .copied()
                .unwrap_or("FNRDP Shared Folder");
            if label.is_empty() || label.len() > 768 || label.chars().any(char::is_control) {
                return Err("Invalid shared-folder label".into());
            }
            let label = CString::new(label).map_err(|_| "Invalid shared-folder label")?;
            unsafe {
                (api.add)(
                    api.model,
                    label.as_ptr(),
                    target.as_ptr(),
                    c"folder-remote".as_ptr(),
                )
            };
        }
        Ok::<_, String>(())
    })();
    match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("Dolphin folder sidebar: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const URL: &str = "remote:/fnrdp-client-folders-0123456789abcdef0123456789abcdef";
    #[test]
    fn sidebar_is_idempotent_removes_duplicates_and_preserves_other_entries() {
        let other = "remote:/fnrdp-client-folders-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned();
        let urls = vec![
            "file:///home/test".into(),
            URL.into(),
            "smb://server/share".into(),
            other,
            URL.into(),
        ];
        assert_eq!(plan(&urls, "add", URL).unwrap(), (false, vec![4]));
        assert_eq!(plan(&urls, "remove", URL).unwrap(), (false, vec![4, 1]));
        assert_eq!(plan(&[], "add", URL).unwrap(), (true, vec![]));
        assert_eq!(plan(&[], "remove", URL).unwrap(), (false, vec![]));
        for bad in [
            "file:///home/test",
            "remote:/",
            "remote:/fnrdp-client-folders-../home",
            &format!("{URL}/Shared"),
        ] {
            assert!(plan(&urls, "remove", bad).is_err());
        }
    }
}
