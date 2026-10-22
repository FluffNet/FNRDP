//! Rust owns file clipboard lifetimes, validation and on-demand FreeRDP streams.
use super::abi::*;
use crate::{
    files::{
        Aliases, Images, MAX_DESCRIPTORS, MAX_ENTRIES, Staging, incoming_uris, local_uris,
        valid_relative,
    },
    json::J,
};
use std::{ffi::CString, path::Path, ptr};
pub struct Files {
    file: *mut std::ffi::c_void,
    local: *mut std::ffi::c_void,
    remote: *mut std::ffi::c_void,
    clip: *mut Clip,
    aliases: Aliases,
    staging: Staging,
    images: Images,
}
impl Files {
    pub unsafe fn new(owner: *mut std::ffi::c_void) -> Self {
        unsafe {
            let local = ClipboardCreate();
            let remote = ClipboardCreate();
            let file = if !local.is_null() && !remote.is_null() {
                cliprdr_file_context_new(owner)
            } else {
                ptr::null_mut()
            };
            if !file.is_null() {
                cliprdr_file_context_set_locally_available(file, 1);
            }
            Self {
                file,
                local,
                remote,
                clip: ptr::null_mut(),
                aliases: Aliases::default(),
                staging: Staging::default(),
                images: Images::default(),
            }
        }
    }
    pub fn available(&self) -> bool {
        !self.file.is_null() && !self.clip.is_null()
    }
    pub unsafe fn attach(&mut self, clip: *mut Clip) -> bool {
        unsafe {
            if self.file.is_null() || clip.is_null() {
                return false;
            }
            self.clip = clip;
            if cliprdr_file_context_init(self.file, clip) == 0 {
                self.detach();
                return false;
            }
            true
        }
    }
    pub unsafe fn detach(&mut self) {
        unsafe {
            if self.clip.is_null() {
                return;
            }
            cliprdr_file_context_uninit(self.file, self.clip);
            (*self.clip).ServerLockClipboardData = None;
            (*self.clip).ServerUnlockClipboardData = None;
            (*self.clip).ServerFileContentsRequest = None;
            (*self.clip).ServerFileContentsResponse = None;
            (*self.clip).custom = ptr::null_mut();
            self.clip = ptr::null_mut();
        }
    }
    pub unsafe fn receive_available(&self) -> bool {
        unsafe { self.available() && cliprdr_file_context_has_local_support(self.file) != 0 }
    }
    pub unsafe fn flags(&self, flags: u32) {
        unsafe {
            if !self.file.is_null() {
                cliprdr_file_context_remote_set_flags(self.file, flags);
            }
        }
    }
    pub unsafe fn caps(&self) -> u32 {
        unsafe {
            if self.available() {
                cliprdr_file_context_current_flags(self.file) | CB_CAN_LOCK_CLIPDATA | 0x20
            } else {
                0
            }
        }
    }
    pub unsafe fn local_changed(&self) {
        unsafe {
            if self.available() {
                cliprdr_file_context_notify_new_client_format_list(self.file);
            }
        }
    }
    pub unsafe fn prepare(&mut self, urls: &J) {
        let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
        if unsafe { self.caps() } & CB_STREAM_FILECLIP_ENABLED != 0 {
            self.staging.prepare(urls, Path::new(&runtime));
        }
    }
    pub unsafe fn image_fallback(&mut self, png: &[u8]) -> Option<J> {
        if unsafe { self.caps() } & CB_STREAM_FILECLIP_ENABLED == 0 {
            return None;
        }
        let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
        self.images.stage(png, Path::new(&runtime)).ok()
    }
    pub unsafe fn remote_changed(&self) {
        unsafe {
            if self.available() {
                cliprdr_file_context_notify_new_server_format_list(self.file);
            }
        }
    }
    pub unsafe fn descriptors(&mut self, urls: &J) -> Vec<u8> {
        unsafe {
            if !self.available() {
                return vec![];
            }
            // Prefer the pinned aliases when available. This still uses the
            // ordinary file clipboard stream, but its paths survive a rename
            // after Windows has already requested the file descriptors.
            if let Some(uris) = self.staging.uris() {
                let result = self.pack(&uris);
                if !result.is_empty() {
                    return result;
                }
            }
            if let Ok(uris) = local_uris(urls, true) {
                let result = self.pack(&uris);
                if !result.is_empty() {
                    return result;
                }
            }
            vec![]
        }
    }
    unsafe fn pack(&mut self, uris: &str) -> Vec<u8> {
        unsafe {
            ClipboardEmpty(self.local);
            let uri = ClipboardGetFormatId(self.local, c"text/uri-list".as_ptr());
            let descriptor = ClipboardGetFormatId(self.local, c"FileGroupDescriptorW".as_ptr());
            if uri == 0
                || descriptor == 0
                || ClipboardSetData(self.local, uri, uris.as_ptr().cast(), uris.len() as u32) == 0
            {
                return vec![];
            }
            let mut length = 0;
            let array =
                ClipboardGetData(self.local, descriptor, &mut length).cast::<FileDescriptor>();
            if array.is_null() {
                return vec![];
            }
            let mut packed = ptr::null_mut();
            let mut size = 0;
            let rc = cliprdr_serialize_file_list_ex(
                cliprdr_file_context_remote_get_flags(self.file),
                array,
                length / std::mem::size_of::<FileDescriptor>() as u32,
                &mut packed,
                &mut size,
            );
            free(array.cast());
            let result = if rc == 0
                && !packed.is_null()
                && size as usize <= MAX_DESCRIPTORS
                && cliprdr_file_context_update_client_data(
                    self.file,
                    uris.as_ptr().cast(),
                    uris.len(),
                ) != 0
            {
                std::slice::from_raw_parts(packed, size as usize).to_vec()
            } else {
                vec![]
            };
            free(packed.cast());
            result
        }
    }
    pub unsafe fn receive(&mut self, data: &[u8]) -> Vec<String> {
        unsafe {
            let trace = |message: &str| {
                if std::env::var_os("FNRDP_TRACE").is_some() {
                    eprintln!("File clipboard: {message}");
                }
            };
            if !self.receive_available() || data.len() > MAX_DESCRIPTORS {
                return vec![];
            }
            let mut array = ptr::null_mut();
            let mut count = 0;
            if cliprdr_parse_file_list(data.as_ptr(), data.len() as u32, &mut array, &mut count)
                != 0
                || array.is_null()
            {
                free(array.cast());
                return vec![];
            }
            let mut valid = count > 0 && count as usize <= MAX_ENTRIES;
            let mut names = Vec::new();
            if valid {
                for f in std::slice::from_raw_parts(array, count as usize) {
                    let end = f.cFileName.iter().position(|v| *v == 0);
                    let name = end
                        .and_then(|n| String::from_utf16(&f.cFileName[..n]).ok())
                        .filter(|s| valid_relative(s));
                    if let Some(name) = name {
                        names.push(name);
                    } else {
                        valid = false;
                    }
                }
            }
            free(array.cast());
            if !valid
                || cliprdr_file_context_update_server_data(
                    self.file,
                    self.remote,
                    data.as_ptr(),
                    data.len(),
                ) == 0
            {
                trace("Invalid descriptors or server file context update failed");
                return vec![];
            }
            ClipboardEmpty(self.remote);
            let descriptor = ClipboardGetFormatId(self.remote, c"FileGroupDescriptorW".as_ptr());
            let uri = ClipboardGetFormatId(self.remote, c"text/uri-list".as_ptr());
            if descriptor == 0
                || uri == 0
                || ClipboardSetData(
                    self.remote,
                    descriptor,
                    data.as_ptr().cast(),
                    data.len() as u32,
                ) == 0
            {
                trace("Could not store file descriptors");
                return vec![];
            }
            let delegate = ClipboardGetDelegate(self.remote);
            if delegate.is_null() || (*delegate).basePath.is_null() {
                trace("No streaming clipboard base path");
                return vec![];
            }
            let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
            let alias = match self.aliases.create(
                Path::new(&super::text((*delegate).basePath)),
                Path::new(&runtime),
            ) {
                Ok(alias) => alias,
                Err(error) => {
                    trace(&error);
                    return vec![];
                }
            };
            let label = CString::new(alias.clone()).unwrap();
            let original = (*delegate).basePath;
            (*delegate).basePath = label.as_ptr().cast_mut();
            let mut size = 0;
            let raw = ClipboardGetData(self.remote, uri, &mut size);
            (*delegate).basePath = original;
            let result = if raw.is_null() {
                trace("Using native file URL fallback for incoming files");
                incoming_uris(Path::new(&alias), &names)
            } else {
                String::from_utf8_lossy(std::slice::from_raw_parts(raw.cast(), size as usize))
                    .lines()
                    .map(|s| s.trim().trim_end_matches('\0').to_owned())
                    .filter(|s| !s.is_empty())
                    .collect()
            };
            free(raw);
            result
        }
    }
}
impl Drop for Files {
    fn drop(&mut self) {
        unsafe {
            self.detach();
            if !self.file.is_null() {
                cliprdr_file_context_free(self.file);
            }
            if !self.local.is_null() {
                ClipboardDestroy(self.local);
            }
            if !self.remote.is_null() {
                ClipboardDestroy(self.remote);
            }
        }
    }
}
