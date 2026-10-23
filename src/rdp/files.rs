//! Rust owns file clipboard lifetimes, validation and on-demand FreeRDP streams.
use super::abi::*;
use crate::{
    files::{
        Aliases, Images, MAX_DESCRIPTORS, MAX_ENTRIES, Staging, incoming_uris, local_uris,
        valid_relative,
    },
    json::J,
};
use std::{collections::BTreeSet, ffi::CString, path::Path, ptr};
pub struct Files {
    file: *mut std::ffi::c_void,
    local: *mut std::ffi::c_void,
    remote: *mut std::ffi::c_void,
    clip: *mut Clip,
    aliases: Aliases,
    staging: Staging,
    images: Images,
    selection_uris: Option<String>,
    locked: BTreeSet<u32>,
    lock_callback: Option<unsafe extern "C" fn(*mut Clip, *const ClipLock) -> u32>,
    unlock_callback: Option<unsafe extern "C" fn(*mut Clip, *const ClipUnlock) -> u32>,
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
                selection_uris: None,
                locked: BTreeSet::new(),
                lock_callback: None,
                unlock_callback: None,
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
            self.lock_callback = (*clip).ServerLockClipboardData;
            self.unlock_callback = (*clip).ServerUnlockClipboardData;
            (*clip).ServerLockClipboardData = Some(lock);
            (*clip).ServerUnlockClipboardData = Some(unlock);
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
            self.lock_callback = None;
            self.unlock_callback = None;
            self.selection_uris = None;
            self.locked.clear();
        }
    }
    unsafe fn lock(&mut self, request: &ClipLock) -> u32 {
        unsafe {
            if self.locked.contains(&request.clipDataId) {
                return 0;
            }
            if self.locked.len() >= 512 {
                return ERROR_ACCESS_DENIED;
            }
            let result = self
                .lock_callback
                .map_or(ERROR_ACCESS_DENIED, |call| call(self.clip, request));
            if result != 0 {
                return result;
            }
            // FreeRDP creates an empty stream for each new Windows lock ID.
            // Bind the current pinned selection to that ID before accepting
            // content requests. Older locked generations remain untouched.
            if let Some(uris) = &self.selection_uris
                && cliprdr_file_context_update_client_data(
                    self.file,
                    uris.as_ptr().cast(),
                    uris.len(),
                ) == 0
            {
                let mut release: ClipUnlock = zero();
                release.clipDataId = request.clipDataId;
                if let Some(call) = self.unlock_callback {
                    call(self.clip, &release);
                }
                return ERROR_ACCESS_DENIED;
            }
            self.locked.insert(request.clipDataId);
            0
        }
    }
    unsafe fn unlock(&mut self, request: &ClipUnlock) -> u32 {
        unsafe {
            let result = self
                .unlock_callback
                .map_or(ERROR_ACCESS_DENIED, |call| call(self.clip, request));
            if result == 0 {
                self.locked.remove(&request.clipDataId);
            }
            result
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
        self.selection_uris = None;
        if unsafe { self.caps() } & CB_STREAM_FILECLIP_ENABLED != 0 {
            self.staging.prepare(urls, Path::new(&runtime));
            self.selection_uris = self.staging.uris().or_else(|| local_uris(urls, true).ok());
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
                // Unlocked peers use stream zero. While locks are held,
                // only their callback may bind a stream: updating the last
                // lock here would overwrite an older paste in progress.
                && ((!self.locked.is_empty()
                    && cliprdr_file_context_remote_get_flags(self.file) & CB_CAN_LOCK_CLIPDATA != 0)
                    || cliprdr_file_context_update_client_data(
                        self.file,
                        uris.as_ptr().cast(),
                        uris.len(),
                    ) != 0)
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
unsafe extern "C" fn lock(clip: *mut Clip, request: *const ClipLock) -> u32 {
    unsafe {
        let runtime = super::runtime((*clip).rdpcontext);
        if super::Runtime::policy(runtime, "clipboard-enabled", [])["enabled"].bool()
            && let Some(files) = &mut (*runtime).files
        {
            return files.lock(&*request);
        }
        ERROR_ACCESS_DENIED
    }
}
unsafe extern "C" fn unlock(clip: *mut Clip, request: *const ClipUnlock) -> u32 {
    unsafe {
        let runtime = super::runtime((*clip).rdpcontext);
        (*runtime)
            .files
            .as_mut()
            .map_or(ERROR_ACCESS_DENIED, |files| files.unlock(&*request))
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::RefCell,
        fs,
        sync::atomic::{AtomicU64, Ordering},
    };
    thread_local! { static RESPONSE: RefCell<(u16, Vec<u8>)> = const { RefCell::new((0, Vec::new())) }; }
    unsafe extern "C" fn response(_: *mut Clip, packet: *const FileResponse) -> u32 {
        unsafe {
            let packet = &*packet;
            let bytes = if packet.cbRequested == 0 {
                vec![]
            } else {
                std::slice::from_raw_parts(packet.requestedData, packet.cbRequested as usize)
                    .to_vec()
            };
            RESPONSE.with(|value| *value.borrow_mut() = (packet.common.msgFlags, bytes));
            0
        }
    }
    unsafe fn read(
        files: &Files,
        lock: u32,
        index: u32,
        offset: u32,
        count: u32,
    ) -> (u16, Vec<u8>) {
        unsafe {
            RESPONSE.with(|value| *value.borrow_mut() = (0, vec![]));
            let mut request: FileRequest = zero();
            request.streamId = 1;
            request.dwFlags = 2;
            request.listIndex = index;
            request.nPositionLow = offset;
            request.cbRequested = count;
            request.haveClipDataId = i32::from(lock != 0);
            request.clipDataId = lock;
            assert_eq!(
                ((*files.clip).ServerFileContentsRequest.unwrap())(files.clip, &request),
                0
            );
            RESPONSE.with(|value| value.borrow().clone())
        }
    }
    unsafe fn lock(files: &mut Files, id: u32) {
        let mut request: ClipLock = zero();
        request.clipDataId = id;
        assert_eq!(unsafe { files.lock(&request) }, 0);
    }
    unsafe fn publish(files: &mut Files, path: &Path) {
        let urls = J::Array(vec![J::obj([
            ("path", path.to_string_lossy().into_owned().into()),
            ("local", true.into()),
        ])]);
        unsafe {
            files.prepare(&urls);
            files.local_changed();
            assert!(!files.descriptors(&urls).is_empty());
        }
    }
    #[test]
    #[ignore = "Requires a working system FreeRDP FUSE clipboard in a logged-in desktop"]
    fn system_clipboard_locks_keep_their_own_streams_across_new_copies() {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let directory = std::env::temp_dir().join(format!(
            "fnrdp-clipboard-locks-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&directory).unwrap();
        let first = directory.join("first.txt");
        let second = directory.join("second.txt");
        fs::write(&first, b"first clipboard generation").unwrap();
        fs::write(&second, b"second clipboard generation").unwrap();
        unsafe {
            let mut clip: Clip = zero();
            clip.ClientFileContentsResponse = Some(response);
            let mut files = Files::new(ptr::null_mut());
            assert!(files.attach(&mut clip));
            files.flags(CB_STREAM_FILECLIP_ENABLED);
            publish(&mut files, &first);
            assert_eq!(read(&files, 0, 0, 0, 1024).1, b"first clipboard generation");
            publish(&mut files, &second);
            assert_eq!(
                read(&files, 0, 0, 0, 1024).1,
                b"second clipboard generation"
            );
            files.flags(CB_STREAM_FILECLIP_ENABLED | CB_CAN_LOCK_CLIPDATA);
            publish(&mut files, &first);
            // Capability support does not require a peer to send a lock.
            assert_eq!(read(&files, 0, 0, 0, 1024).1, b"first clipboard generation");
            lock(&mut files, 11);
            assert_eq!(
                read(&files, 11, 0, 0, 1024),
                (
                    CB_RESPONSE_OK as u16,
                    b"first clipboard generation".to_vec()
                )
            );
            fs::rename(&first, directory.join("renamed.txt")).unwrap();
            publish(&mut files, &second);
            lock(&mut files, 22);
            lock(&mut files, 11); // A repeated old lock must not bind the new selection.
            assert_eq!(
                read(&files, 11, 0, 0, 1024).1,
                b"first clipboard generation"
            );
            assert_eq!(
                read(&files, 22, 0, 0, 1024).1,
                b"second clipboard generation"
            );
            for id in 30..50 {
                lock(&mut files, id); // Windows may lock before requesting descriptors.
                publish(&mut files, &second);
                assert_eq!(read(&files, id, 0, 7, 9).1, b"clipboard");
                let mut release: ClipUnlock = zero();
                release.clipDataId = id;
                assert_eq!(files.unlock(&release), 0);
                assert!(!files.locked.contains(&id));
            }
            assert_eq!(
                read(&files, 11, 0, 0, 1024).1,
                b"first clipboard generation"
            );
            assert_eq!(
                read(&files, 22, 0, 0, 1024).1,
                b"second clipboard generation"
            );
            assert_eq!(read(&files, 22, 1, 0, 1024).0, CB_RESPONSE_FAIL as u16);
        }
        fs::remove_dir_all(directory).unwrap();
    }
}
