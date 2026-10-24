//! Clipboard channel callbacks enqueue owned data. Wayland runs only on the peer thread.
use super::desktop::clipboard::{Clipboard, Content};
use super::*;
use std::{
    collections::{BTreeMap, VecDeque},
    io::Write,
    sync::Mutex,
};
const LIMIT: usize = 64 * 1024 * 1024;
enum Event {
    Acknowledged(bool),
    Formats(Vec<(u32, String)>),
    Request(u32),
    Data(Vec<u8>, bool),
    FileRequest(FileRequest),
    FileData(u32, Vec<u8>, bool),
    Lock(u32),
    Unlock(u32),
}
#[derive(Default)]
struct Events {
    queue: VecDeque<Event>,
}
struct FileSource {
    incoming: files::Incoming,
    lock: Option<u32>,
    touched: Instant,
}
struct Receiving {
    request: file_view::ReadRequest,
    size: u64,
    offset: u64,
    lock: Option<u32>,
}
fn requested_formats(formats: Vec<(u32, String)>) -> VecDeque<(u32, String)> {
    let files = formats
        .iter()
        .any(|(_, name)| name == "FileGroupDescriptorW");
    let png = formats.iter().any(|(_, name)| name == "PNG");
    let mut formats: VecDeque<_> = formats
        .into_iter()
        .filter(|(id, name)| {
            if files {
                // Explorer may offer thumbnails/text alongside actual files. A
                // failed file transfer must not silently become an image paste.
                matches!(
                    name.as_str(),
                    "FileGroupDescriptorW" | crate::drop_protocol::REQUEST
                )
            } else {
                *id == 13
                    || (*id == 8 && !png)
                    || matches!(name.as_str(), "PNG" | "HTML Format" | "Rich Text Format")
            }
        })
        .collect();
    if let Some(index) = formats
        .iter()
        .position(|(_, name)| name == crate::drop_protocol::REQUEST)
    {
        let request = formats.remove(index).unwrap();
        formats.push_front(request);
    }
    formats
}
#[derive(Default)]
struct RequestGate {
    generation: u64,
    outstanding: Option<(u32, String, u64)>,
}
impl RequestGate {
    fn changed(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }
    fn waiting(&self) -> bool {
        self.outstanding.is_some()
    }
    fn issue(&mut self, value: (u32, String)) -> bool {
        if self.waiting() {
            return false;
        }
        self.outstanding = Some((value.0, value.1, self.generation));
        true
    }
    fn complete(&mut self) -> Option<(u32, String)> {
        let (id, name, generation) = self.outstanding.take()?;
        (generation == self.generation).then_some((id, name))
    }
}
unsafe extern "C" {
    fn cliprdr_server_context_new(vcm: *mut c_void) -> *mut HostClip;
    fn cliprdr_server_context_free(clip: *mut HostClip);
}
unsafe extern "C" fn legacy_capabilities(_: *mut HostClip, _: *const c_void) -> u32 {
    // Original XP/Server 2003 clients predate capability negotiation. Their
    // initialization starts at Monitor Ready and uses fixed-length names.
    0
}
pub(super) unsafe fn legacy_client(context: *mut Context) -> bool {
    unsafe {
        freerdp_settings_get_uint32((*context).settings, FreeRDP_SelectedProtocol) == 0
            && freerdp_settings_get_uint32((*context).settings, FreeRDP_ClientBuild) <= 3790
    }
}
unsafe fn push(clip: *mut HostClip, event: Event) {
    unsafe {
        let q = &*(*clip).custom.cast::<Mutex<Events>>();
        if let Ok(mut q) = q.lock() {
            if q.queue.len() < 16 {
                q.queue.push_back(event);
            }
        }
    }
}
unsafe extern "C" fn formats(clip: *mut HostClip, list: *const ClipFormats) -> u32 {
    unsafe {
        if list.is_null()
            || (*list).numFormats > 256
            || ((*list).numFormats > 0 && (*list).formats.is_null())
        {
            return 13;
        }
        let mut values = Vec::new();
        for i in 0..(*list).numFormats as usize {
            let f = &*(*list).formats.add(i);
            let name = if f.formatName.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(f.formatName)
                    .to_string_lossy()
                    .into_owned()
            };
            if name.len() < 256 {
                values.push((f.formatId, name));
            }
        }
        eprintln!(
            "Clipboard formats: text={}, image={}, html={}, rtf={}, files={}; file streaming={}, huge files={}, locking={}",
            values.iter().any(|(id, _)| *id == 13),
            values.iter().any(|(id, n)| *id == 8 || n == "PNG"),
            values.iter().any(|(_, n)| n == "HTML Format"),
            values.iter().any(|(_, n)| n == "Rich Text Format"),
            values.iter().any(|(_, n)| n == "FileGroupDescriptorW"),
            (*clip).streamFileClipEnabled,
            (*clip).hasHugeFileSupport,
            (*clip).canLockClipData
        );
        let mut ack: ClipAck = zero();
        ack.common.msgType = CB_FORMAT_LIST_RESPONSE as u16;
        ack.common.msgFlags = CB_RESPONSE_OK as u16;
        if let Some(send) = (*clip).ServerFormatListResponse {
            send(clip, &ack);
        }
        push(clip, Event::Formats(values));
        0
    }
}
unsafe extern "C" fn request(clip: *mut HostClip, r: *const ClipRequest) -> u32 {
    unsafe {
        if !r.is_null() {
            eprintln!("Clipboard data request: format {}", (*r).requestedFormatId);
            push(clip, Event::Request((*r).requestedFormatId));
        }
        0
    }
}
unsafe extern "C" fn acknowledged(clip: *mut HostClip, ack: *const ClipAck) -> u32 {
    unsafe {
        if !ack.is_null() {
            push(
                clip,
                Event::Acknowledged((*ack).common.msgFlags & CB_RESPONSE_OK as u16 != 0),
            );
        }
    }
    0
}
unsafe extern "C" fn response(clip: *mut HostClip, r: *const ClipResponse) -> u32 {
    unsafe {
        if r.is_null() {
            return 13;
        }
        let n = (*r).common.dataLen as usize;
        let ok = (*r).common.msgFlags & CB_RESPONSE_OK as u16 != 0
            && n <= LIMIT
            && (n == 0 || !(*r).requestedFormatData.is_null());
        let bytes = if ok && n > 0 {
            std::slice::from_raw_parts((*r).requestedFormatData, n).to_vec()
        } else {
            Vec::new()
        };
        push(clip, Event::Data(bytes, ok));
        0
    }
}
unsafe extern "C" fn file_request(clip: *mut HostClip, r: *const FileRequest) -> u32 {
    unsafe {
        if !r.is_null() {
            if std::env::var_os("FNRDP_TRACE").is_some() {
                eprintln!(
                    "Clipboard file request: index={}, flags={}, count={}",
                    (*r).listIndex,
                    (*r).dwFlags,
                    (*r).cbRequested
                );
            }
            push(clip, Event::FileRequest(*r));
        }
        0
    }
}
unsafe extern "C" fn file_response(clip: *mut HostClip, r: *const FileResponse) -> u32 {
    unsafe {
        if r.is_null() {
            return 13;
        }
        let n = (*r).cbRequested as usize;
        let ok = (*r).common.msgFlags & CB_RESPONSE_OK as u16 != 0
            && n <= 1024 * 1024
            && (n == 0 || !(*r).requestedData.is_null());
        let bytes = if ok && n > 0 {
            std::slice::from_raw_parts((*r).requestedData, n).to_vec()
        } else {
            Vec::new()
        };
        push(clip, Event::FileData((*r).streamId, bytes, ok));
        0
    }
}
unsafe extern "C" fn lock(clip: *mut HostClip, r: *const HostClipLock) -> u32 {
    if !r.is_null() {
        unsafe {
            push(clip, Event::Lock((*r).clipDataId));
        }
    }
    0
}
unsafe extern "C" fn unlock(clip: *mut HostClip, r: *const HostClipUnlock) -> u32 {
    if !r.is_null() {
        unsafe {
            push(clip, Event::Unlock((*r).clipDataId));
        }
    }
    0
}
pub struct Channel {
    clip: *mut HostClip,
    _events: Box<Mutex<Events>>,
    wayland: Clipboard,
    local: Content,
    remote: Content,
    pending: VecDeque<(u32, String)>,
    requests: RequestGate,
    last_poll: Instant,
    list_pending: bool,
    dirty: bool,
    attempts: u8,
    retry_at: Instant,
    outgoing: files::Outgoing,
    pinned: std::collections::BTreeMap<u32, files::Outgoing>,
    cache: files::Cache,
    view: Option<file_view::View>,
    incoming: Option<files::Incoming>,
    incoming_current: bool,
    sources: BTreeMap<String, FileSource>,
    selected_source: Option<String>,
    receive_queue: VecDeque<file_view::ReadRequest>,
    receiving: Option<Receiving>,
    range_requested: Option<(u32, u32, Instant)>,
    source_cleanup: Instant,
    progress: Option<file_progress::Job>,
    file_requested: Option<(u32, u32, Instant)>,
    stream: u32,
    remote_lock: Option<u32>,
    cap_pending: bool,
    cap_sent: bool,
    drop_point: Option<(i32, i32)>,
    ready_drop: Option<((i32, i32), Vec<u8>)>,
}
impl Channel {
    pub unsafe fn new(vcm: *mut c_void, context: *mut Context) -> Result<Self, String> {
        unsafe {
            let cache = files::Cache::new()?;
            let wayland = Clipboard::new()?;
            let clip = cliprdr_server_context_new(vcm);
            if clip.is_null() {
                return Err("Cannot initialize clipboard channel".into());
            }
            let mut events = Box::new(Mutex::new(Events::default()));
            (*clip).custom = (&mut *events as *mut Mutex<Events>).cast();
            (*clip).rdpcontext = context;
            // Pre-capability clients use the original fixed-length names and
            // may never send Client Capabilities to disable newer extensions.
            // Modern TLS/NLA sessions retain all existing clipboard features.
            let legacy = legacy_client(context);
            let extensions = i32::from(!legacy);
            (*clip).useLongFormatNames = extensions;
            (*clip).streamFileClipEnabled = extensions;
            (*clip).fileClipNoFilePaths = extensions;
            (*clip).canLockClipData = extensions;
            (*clip).hasHugeFileSupport = extensions;
            if legacy {
                (*clip).ServerCapabilities = Some(legacy_capabilities);
            }
            (*clip).ClientLockClipboardData = Some(lock);
            (*clip).ClientUnlockClipboardData = Some(unlock);
            (*clip).ClientFormatList = Some(formats);
            (*clip).ClientFormatListResponse = Some(acknowledged);
            (*clip).ClientFormatDataRequest = Some(request);
            (*clip).ClientFormatDataResponse = Some(response);
            (*clip).ClientFileContentsRequest = Some(file_request);
            (*clip).ClientFileContentsResponse = Some(file_response);
            if (*clip).Start.unwrap()(clip) != 0 {
                cliprdr_server_context_free(clip);
                return Err("Cannot start clipboard channel".into());
            }
            // Set up the read-only file view while the connection is still
            // starting, before normal audio/video delivery. Copy must not wait
            // for a user helper to start in the live presentation loop.
            let view = if legacy {
                None
            } else {
                match file_view::View::start(cache.path()) {
                    Ok(view) => Some(view),
                    Err(error) => {
                        eprintln!("Clipboard streaming: {error}");
                        None
                    }
                }
            };
            Ok(Self {
                clip,
                _events: events,
                wayland,
                local: Content::new(),
                remote: Content::new(),
                pending: VecDeque::new(),
                requests: Default::default(),
                last_poll: Instant::now(),
                list_pending: false,
                dirty: false,
                attempts: 0,
                retry_at: Instant::now(),
                outgoing: Default::default(),
                pinned: Default::default(),
                cache,
                view,
                incoming: None,
                incoming_current: false,
                sources: BTreeMap::new(),
                selected_source: None,
                receive_queue: VecDeque::new(),
                receiving: None,
                range_requested: None,
                source_cleanup: Instant::now(),
                progress: None,
                file_requested: None,
                stream: 0,
                remote_lock: None,
                cap_pending: false,
                cap_sent: false,
                drop_point: None,
                ready_drop: None,
            })
        }
    }
    pub fn poll(&mut self) {
        unsafe {
            let events = if let Ok(mut q) = self._events.lock() {
                q.queue.drain(..).collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            for event in events {
                match event {
                    Event::Acknowledged(ok) => {
                        self.list_pending = false;
                        if ok {
                            self.attempts = 0;
                        } else if self.attempts < 3 {
                            self.dirty = true;
                            self.retry_at = Instant::now() + Duration::from_millis(500);
                        } else {
                            eprintln!(
                                "The client rejected clipboard ownership after three attempts"
                            );
                        }
                    }
                    Event::Formats(formats) => {
                        self.cap_pending |= !self.cap_sent
                            && formats
                                .iter()
                                .any(|(_, name)| name == crate::drop_protocol::CAPABILITY);
                        self.drop_point = None;
                        self.ready_drop = None;
                        self.dirty = false;
                        self.attempts = 0;
                        self.pending = requested_formats(formats);
                        // Never let Paste read the previous generation while a
                        // new file selection is still being retrieved.
                        self.wayland.set(Content::new());
                        self.local.clear();
                        self.remote.clear();
                        self.requests.changed();
                        // A clipboard replacement must not tear down a file
                        // source already being consumed by KIO. Its remote lock
                        // pins the old generation until all ranges arrive.
                        self.incoming_current = false;
                        self.selected_source = None;
                        if self.incoming.as_ref().is_some_and(|i| !i.reading()) {
                            self.incoming = None;
                        }
                        if self.incoming.is_none() {
                            self.unlock_remote();
                            self.progress.take();
                            self.file_requested = None;
                        }
                        if self.pending.is_empty() {
                            self.wayland.set(Content::new());
                            self.local.clear();
                        }
                    }
                    Event::Request(id) => {
                        let bytes = self.data(id);
                        let mut response: ClipResponse = zero();
                        response.common.msgType = CB_FORMAT_DATA_RESPONSE as u16;
                        response.common.msgFlags = if bytes.is_some() {
                            CB_RESPONSE_OK
                        } else {
                            CB_RESPONSE_FAIL
                        } as u16;
                        let bytes = bytes.unwrap_or_default();
                        response.common.dataLen = bytes.len() as u32;
                        response.requestedFormatData = bytes.as_ptr();
                        if let Some(send) = (*self.clip).ServerFormatDataResponse {
                            send(self.clip, &response);
                        }
                    }
                    Event::Data(bytes, ok) => {
                        if std::env::var_os("FNRDP_TRACE").is_some() {
                            eprintln!(
                                "Clipboard format response: {} bytes, success {ok}, pending {:?}",
                                bytes.len(),
                                self.requests.outstanding
                            );
                        }
                        if let Some((id, name)) = self.requests.complete() {
                            if ok {
                                match (id, name.as_str()) {
                                    (13, _) => {
                                        let units = bytes
                                            .chunks_exact(2)
                                            .map(|v| u16::from_le_bytes([v[0], v[1]]))
                                            .take_while(|v| *v != 0)
                                            .collect::<Vec<_>>();
                                        let text =
                                            String::from_utf16_lossy(&units).replace("\r\n", "\n");
                                        self.remote.insert(
                                            "text/plain;charset=utf-8".into(),
                                            text.into_bytes(),
                                        );
                                    }
                                    (_, "PNG") => {
                                        if crate::rdp::Image::decode(&bytes, 1).width > 0 {
                                            self.remote.insert("image/png".into(), bytes);
                                        }
                                    }
                                    (8, _) => {
                                        let png = crate::rdp::Image::decode(&bytes, 2).encode(1);
                                        if !png.is_empty() {
                                            self.remote.insert("image/png".into(), png);
                                        }
                                    }
                                    (_, "HTML Format") => {
                                        self.remote.insert("text/html".into(), decode_html(&bytes));
                                    }
                                    (_, "Rich Text Format") => {
                                        self.remote.insert("text/rtf".into(), bytes);
                                    }
                                    (_, crate::drop_protocol::REQUEST) => {
                                        self.drop_point = crate::drop_protocol::decode(&bytes);
                                    }
                                    (_, "FileGroupDescriptorW") => match if self.view.is_none() {
                                        Err("Private clipboard streaming is unavailable".into())
                                    } else if self.sources.len() >= 128 {
                                        Err("Too many clipboard file selections are still in use"
                                            .into())
                                    } else {
                                        self.cache.begin_streaming(&bytes)
                                    } {
                                        Ok(incoming) => {
                                            self.incoming_current = true;
                                            self.incoming = Some(incoming);
                                        }
                                        Err(e) => {
                                            eprintln!("File clipboard: {e}");
                                            self.unlock_remote();
                                        }
                                    },
                                    _ => {}
                                }
                            } else if self.incoming.is_none() {
                                self.unlock_remote();
                            }
                        }
                        if self.pending.is_empty()
                            && self.incoming.is_none()
                            && !self.remote.is_empty()
                        {
                            self.wayland.set(self.remote.clone());
                            self.local = self.remote.clone();
                        }
                    }
                    Event::FileRequest(r) => {
                        let offset = u64::from(r.nPositionLow) | (u64::from(r.nPositionHigh) << 32);
                        let source = if r.haveClipDataId != 0 {
                            self.pinned.get_mut(&r.clipDataId)
                        } else {
                            Some(&mut self.outgoing)
                        };
                        let bytes = source.and_then(|source| {
                            source.request(r.listIndex, r.dwFlags, offset, r.cbRequested)
                        });
                        let mut response: FileResponse = zero();
                        response.common.msgType = CB_FILECONTENTS_RESPONSE as u16;
                        response.common.msgFlags = if bytes.is_some() {
                            CB_RESPONSE_OK
                        } else {
                            CB_RESPONSE_FAIL
                        } as u16;
                        let bytes = bytes.unwrap_or_default();
                        response.streamId = r.streamId;
                        response.cbRequested = bytes.len() as u32;
                        response.common.dataLen = response.cbRequested + 4;
                        response.requestedData = bytes.as_ptr();
                        if let Some(send) = (*self.clip).ServerFileContentsResponse {
                            send(self.clip, &response);
                        }
                    }
                    Event::FileData(id, bytes, ok) => {
                        if self
                            .range_requested
                            .is_some_and(|(stream, _, _)| stream == id)
                        {
                            let (_, expected, _) = self.range_requested.take().unwrap();
                            if let Some(receiving) = &mut self.receiving {
                                if receiving.request.active()
                                    && ok
                                    && !bytes.is_empty()
                                    && bytes.len() <= expected as usize
                                {
                                    if receiving.request.file.write_all(&bytes).is_ok() {
                                        receiving.offset += bytes.len() as u64;
                                    } else {
                                        receiving.request.finish(false);
                                        self.receiving = None;
                                    }
                                } else {
                                    receiving.request.finish(false);
                                    self.receiving = None;
                                }
                            }
                            continue;
                        }
                        if self
                            .file_requested
                            .is_some_and(|(stream, _, _)| stream == id)
                        {
                            let (_, expected, _) = self.file_requested.take().unwrap();
                            let result = if !ok || bytes.len() > expected as usize {
                                Err("The client rejected the file request or returned an invalid length".into())
                            } else {
                                self.incoming
                                    .as_mut()
                                    .ok_or_else(|| "File transfer no longer exists".to_string())
                                    .and_then(|incoming| incoming.append(&bytes))
                            };
                            if let Err(error) = result {
                                self.fail_files(&error);
                            }
                        }
                    }
                    Event::Lock(id) => {
                        if !self.pinned.contains_key(&id) && self.pinned.len() < 8 {
                            if let Ok(files) = self.outgoing.pin() {
                                self.pinned.insert(id, files);
                            }
                        }
                    }
                    Event::Unlock(id) => {
                        self.pinned.remove(&id);
                    }
                }
            }
            if !self.requests.waiting()
                && !(self.incoming.is_some()
                    && self
                        .pending
                        .front()
                        .is_some_and(|(_, name)| name == "FileGroupDescriptorW"))
            {
                if let Some(next) = self.pending.pop_front() {
                    // Lock before requesting descriptors: FreeRDP associates the
                    // descriptor snapshot with the currently selected lock ID.
                    if next.1 == "FileGroupDescriptorW" && (*self.clip).canLockClipData != 0 {
                        self.stream = self.stream.wrapping_add(1);
                        let mut lock: HostClipLock = zero();
                        lock.common.msgType = 10;
                        lock.common.dataLen = 4;
                        lock.clipDataId = self.stream;
                        if (*self.clip)
                            .ServerLockClipboardData
                            .is_some_and(|send| send(self.clip, &lock) == 0)
                        {
                            self.remote_lock = Some(self.stream);
                        }
                    }
                    let mut r: ClipRequest = zero();
                    r.common.msgType = CB_FORMAT_DATA_REQUEST as u16;
                    r.requestedFormatId = next.0;
                    if std::env::var_os("FNRDP_TRACE").is_some() {
                        eprintln!("Clipboard requesting format {} ({})", next.0, next.1);
                    }
                    self.requests.issue(next);
                    if let Some(send) = (*self.clip).ServerFormatDataRequest {
                        send(self.clip, &r);
                    }
                }
            }
            if self
                .file_requested
                .is_some_and(|(_, _, at)| at.elapsed() > Duration::from_secs(60))
            {
                self.fail_files("File clipboard download timed out");
            }
            if self
                .incoming
                .as_ref()
                .is_some_and(|incoming| incoming.cancelled())
                || self
                    .progress
                    .as_mut()
                    .is_some_and(|progress| progress.cancelled())
            {
                self.fail_files("File transfer cancelled");
            }
            if let (Some(progress), Some(incoming)) = (&mut self.progress, &self.incoming) {
                progress.update(incoming.progress());
            }
            'file_poll: {
                if self.file_requested.is_none() {
                    if let Some(incoming) = self.incoming.as_mut() {
                        match incoming.next() {
                            Ok(Some((index, flags, offset, count))) => {
                                if self.incoming_current
                                    && !self.remote.contains_key("text/uri-list")
                                {
                                    if let Some(uris) = self
                                        .view
                                        .as_ref()
                                        .and_then(|view| incoming.streaming_uris(view.path()))
                                    {
                                        // The native destination consumes this view as
                                        // network bytes arrive. Start a drop with the
                                        // verified metadata, not a second cache-copy job.
                                        if let Some(point) = self.drop_point.take() {
                                            self.ready_drop = Some((point, uris.clone()));
                                        }
                                        self.remote.insert("text/uri-list".into(), uris);
                                        self.wayland.set(self.remote.clone());
                                        self.local = self.remote.clone();
                                    }
                                }
                                // A normal file Copy offers metadata only. Download
                                // bytes when a native application reads the view.
                                if flags == 2
                                    && self.view.is_some()
                                    && incoming.streamable()
                                    && !incoming.reading()
                                    && self.drop_point.is_none()
                                {
                                    break 'file_poll;
                                }
                                // Native file managers already report the copy of
                                // the streaming view, including its network wait.
                                // Only eager transfers without that view need our job.
                                if flags == 2 && self.view.is_none() && self.progress.is_none() {
                                    self.progress = file_progress::Job::new();
                                }
                                self.stream = self.stream.wrapping_add(1);
                                let mut r: FileRequest = zero();
                                r.common.msgType = CB_FILECONTENTS_REQUEST as u16;
                                r.streamId = self.stream;
                                r.listIndex = index;
                                r.dwFlags = flags;
                                r.nPositionLow = offset as u32;
                                r.nPositionHigh = (offset >> 32) as u32;
                                r.cbRequested = count;
                                if let Some(id) = self.remote_lock {
                                    r.haveClipDataId = 1;
                                    r.clipDataId = id;
                                }
                                self.file_requested = Some((self.stream, count, Instant::now()));
                                if let Some(send) = (*self.clip).ServerFileContentsRequest {
                                    send(self.clip, &r);
                                }
                            }
                            Ok(None) => {
                                let uris = self
                                    .view
                                    .as_ref()
                                    .and_then(|view| incoming.streaming_uris(view.path()))
                                    .unwrap_or_else(|| incoming.uris());
                                if self.incoming_current {
                                    if let Some(point) = self.drop_point.take() {
                                        self.ready_drop = Some((point, uris.clone()));
                                    }
                                    self.remote.insert("text/uri-list".into(), uris);
                                    self.wayland.set(self.remote.clone());
                                    self.local = self.remote.clone();
                                }
                                if let Some(progress) = &mut self.progress {
                                    progress.complete(incoming.progress());
                                }
                                if self.view.is_some() {
                                    let incoming = self.incoming.take().unwrap();
                                    let generation = incoming.generation();
                                    if self.incoming_current {
                                        self.selected_source = Some(generation.clone());
                                    }
                                    self.sources.insert(
                                        generation,
                                        FileSource {
                                            incoming,
                                            lock: self.remote_lock.take(),
                                            touched: Instant::now(),
                                        },
                                    );
                                } else {
                                    self.incoming = None;
                                    self.unlock_remote();
                                }
                                if let Some(mut progress) = self.progress.take() {
                                    progress.finish("");
                                }
                            }
                            Err(e) => self.fail_files(&e),
                        }
                    }
                }
            }
            self.poll_streaming();
            if self.last_poll.elapsed() >= Duration::from_millis(250) {
                self.last_poll = Instant::now();
                if let Some(content) = self.wayland.poll() {
                    // A new owner must refresh the client even when it copied
                    // identical bytes. Its previous delayed source can be gone
                    // after reconnecting. Our own Wayland sources are skipped.
                    if !content.is_empty() || !self.local.is_empty() {
                        self.selected_source = None;
                        self.local = content;
                        self.outgoing = Default::default();
                        if let Some(uris) = self.local.get("text/uri-list") {
                            if let Err(e) = self.outgoing.prepare(uris) {
                                eprintln!("File clipboard: {e}");
                                self.outgoing = Default::default();
                            }
                        }
                        self.dirty = true;
                        self.attempts = 0;
                        self.retry_at = Instant::now();
                    }
                }
            }
            if self.cap_pending && !self.list_pending {
                let name = CString::new(crate::drop_protocol::CAPABILITY).unwrap();
                let mut format: ClipFormat = zero();
                format.formatId = crate::drop_protocol::CAPABILITY_ID;
                format.formatName = name.as_ptr().cast_mut();
                let mut list: ClipFormats = zero();
                list.common.msgType = CB_FORMAT_LIST as u16;
                list.numFormats = 1;
                list.formats = &mut format;
                if (*self.clip)
                    .ServerFormatList
                    .is_some_and(|send| send(self.clip, &list) == 0)
                {
                    self.list_pending = true;
                    self.cap_pending = false;
                    self.cap_sent = true;
                }
            } else if self.dirty && !self.list_pending && Instant::now() >= self.retry_at {
                self.advertise();
            }
        }
    }
    fn poll_streaming(&mut self) {
        if let Some(view) = &self.view {
            for _ in 0..32 {
                match view.request() {
                    Ok(Some(request)) => {
                        if self.receive_queue.len() < 64 {
                            self.receive_queue.push_back(request);
                        } else {
                            request.finish(false);
                        }
                    }
                    Ok(None) => break,
                    Err(error) => {
                        eprintln!("Clipboard reader: {error}");
                        break;
                    }
                }
            }
        }
        // Release a closed reader's capability immediately. A late response
        // keeps its old stream ID, so it cannot write into the next transfer.
        if self.receiving.as_ref().is_some_and(|r| !r.request.active()) {
            self.receiving = None;
            self.range_requested = None;
        }
        if self
            .range_requested
            .is_some_and(|(_, _, at)| at.elapsed() > Duration::from_secs(60))
        {
            self.range_requested = None;
            if let Some(receiving) = self.receiving.take() {
                receiving.request.finish(false);
            }
        }
        if self.range_requested.is_none() {
            if self.receiving.as_ref().is_some_and(|r| r.offset == r.size) {
                let receiving = self.receiving.take().unwrap();
                let ok = receiving.request.file.sync_all().is_ok()
                    && receiving
                        .request
                        .file
                        .metadata()
                        .is_ok_and(|m| m.len() == receiving.size);
                receiving.request.finish(ok);
            }
            while self.receiving.is_none() {
                let Some(request) = self.receive_queue.pop_front() else {
                    break;
                };
                if !request.active() {
                    continue;
                }
                let Some(source) = self.sources.get_mut(&request.generation) else {
                    request.finish(false);
                    continue;
                };
                let Some(size) = source.incoming.size(request.index) else {
                    request.finish(false);
                    continue;
                };
                source.touched = Instant::now();
                self.receiving = Some(Receiving {
                    request,
                    size,
                    offset: 0,
                    lock: source.lock,
                });
            }
            if let Some(receiving) = &self.receiving {
                if receiving.size == 0 {
                    receiving.request.finish(true);
                    self.receiving = None;
                    return;
                }
                self.stream = self.stream.wrapping_add(1);
                let count = (receiving.size - receiving.offset).min(files::BLOCK as u64) as u32;
                let mut request: FileRequest = zero();
                request.common.msgType = CB_FILECONTENTS_REQUEST as u16;
                request.streamId = self.stream;
                request.listIndex = receiving.request.index;
                request.dwFlags = 2;
                request.nPositionLow = receiving.offset as u32;
                request.nPositionHigh = (receiving.offset >> 32) as u32;
                request.cbRequested = count;
                if let Some(id) = receiving.lock {
                    request.haveClipDataId = 1;
                    request.clipDataId = id;
                }
                self.range_requested = Some((self.stream, count, Instant::now()));
                unsafe {
                    if !(*self.clip)
                        .ServerFileContentsRequest
                        .is_some_and(|send| send(self.clip, &request) == 0)
                    {
                        self.range_requested = None;
                        if let Some(receiving) = self.receiving.take() {
                            receiving.request.finish(false);
                        }
                    }
                }
            }
        }
        if self.source_cleanup.elapsed() > Duration::from_secs(1) {
            self.source_cleanup = Instant::now();
            let expired: Vec<_> = self
                .sources
                .iter_mut()
                .filter_map(|(generation, source)| {
                    if self.selected_source.as_ref() == Some(generation)
                        || source.incoming.has_readers()
                    {
                        source.touched = Instant::now();
                        None
                    } else if source.touched.elapsed() > Duration::from_secs(120) {
                        Some(generation.clone())
                    } else {
                        None
                    }
                })
                .collect();
            for generation in expired {
                if let Some(source) = self.sources.remove(&generation) {
                    unsafe {
                        self.unlock_id(source.lock);
                    }
                }
            }
        }
    }
    fn fail_files(&mut self, error: &str) {
        eprintln!("File clipboard: {error}");
        self.incoming = None;
        self.file_requested = None;
        unsafe {
            self.unlock_remote();
        }
        if let Some(mut progress) = self.progress.take() {
            progress.finish(error);
        }
    }
    pub fn owns_files(&mut self, uris: &[u8]) -> bool {
        self.wayland.owns("text/uri-list", uris)
    }
    pub fn take_native_drop(&mut self) -> Option<((i32, i32), Vec<u8>)> {
        self.ready_drop.take()
    }
    unsafe fn unlock_remote(&mut self) {
        let id = self.remote_lock.take();
        unsafe {
            self.unlock_id(id);
        }
    }
    unsafe fn unlock_id(&mut self, id: Option<u32>) {
        unsafe {
            if let Some(id) = id {
                let mut r: HostClipUnlock = zero();
                r.common.msgType = 11;
                r.common.dataLen = 4;
                r.clipDataId = id;
                if let Some(send) = (*self.clip).ServerUnlockClipboardData {
                    send(self.clip, &r);
                }
            }
        }
    }
    unsafe fn advertise(&mut self) {
        unsafe {
            let mut names = Vec::new();
            let mut formats = Vec::new();
            for (id, name, present) in [
                (13, "", self.text().is_some()),
                (0xc001, "HTML Format", self.local.contains_key("text/html")),
                (0xc002, "Rich Text Format", self.rtf().is_some()),
                (0xc003, "PNG", self.local.contains_key("image/png")),
                (8, "", self.local.contains_key("image/png")),
                (0xc004, "FileGroupDescriptorW", self.outgoing.available()),
                (0xc005, "FileContents", self.outgoing.available()),
            ] {
                if present {
                    let mut f: ClipFormat = zero();
                    f.formatId = id;
                    if !name.is_empty() {
                        names.push(CString::new(name).unwrap());
                        f.formatName = names.last().unwrap().as_ptr().cast_mut();
                    }
                    formats.push(f);
                }
            }
            let mut list: ClipFormats = zero();
            eprintln!("Host clipboard advertisement: {} format(s)", formats.len());
            list.common.msgType = CB_FORMAT_LIST as u16;
            list.numFormats = formats.len() as u32;
            list.formats = formats.as_mut_ptr();
            if let Some(send) = (*self.clip).ServerFormatList {
                self.attempts = self.attempts.saturating_add(1);
                self.list_pending = send(self.clip, &list) == 0;
                self.dirty = !self.list_pending;
                self.retry_at = Instant::now() + Duration::from_millis(500);
                if self.attempts >= 3 && !self.list_pending {
                    self.dirty = false;
                }
            }
        }
    }
    fn text(&self) -> Option<&Vec<u8>> {
        ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"]
            .iter()
            .find_map(|m| self.local.get(*m))
    }
    fn rtf(&self) -> Option<&Vec<u8>> {
        ["text/rtf", "application/rtf"]
            .iter()
            .find_map(|m| self.local.get(*m))
    }
    fn data(&self, id: u32) -> Option<Vec<u8>> {
        match id {
            13 => Some(
                String::from_utf8_lossy(self.text()?)
                    .replace("\r\n", "\n")
                    .replace('\n', "\r\n")
                    .encode_utf16()
                    .chain([0])
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            ),
            0xc001 => Some(encode_html(self.local.get("text/html")?)),
            0xc002 => {
                let mut bytes = self.rtf()?.clone();
                if bytes.last() != Some(&0) {
                    bytes.push(0);
                }
                Some(bytes)
            }
            0xc003 => self.local.get("image/png").cloned(),
            8 => Some(crate::rdp::Image::decode(self.local.get("image/png")?, 1).encode(2)),
            0xc004 => Some(self.outgoing.descriptors()),
            _ => None,
        }
    }
}
impl Drop for Channel {
    fn drop(&mut self) {
        self.view.take();
        unsafe {
            if let Some(stop) = (*self.clip).Stop {
                stop(self.clip);
            }
            cliprdr_server_context_free(self.clip);
        }
    }
}
fn encode_html(bytes: &[u8]) -> Vec<u8> {
    let header = |start: usize, end: usize| {
        format!(
            "Version:0.9\r\nStartHTML:{start:010}\r\nEndHTML:{end:010}\r\nStartFragment:{start:010}\r\nEndFragment:{end:010}\r\n"
        )
    };
    let start = header(0, 0).len();
    let mut out = header(start, start + bytes.len()).into_bytes();
    out.extend_from_slice(bytes);
    out
}
fn decode_html(bytes: &[u8]) -> Vec<u8> {
    let header = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]);
    let offset = |key: &str| {
        header.lines().find_map(|line| {
            line.strip_prefix(key)
                .and_then(|v| v.trim().parse::<usize>().ok())
        })
    };
    if let (Some(start), Some(end)) = (offset("StartFragment:"), offset("EndFragment:")) {
        if start <= end && end <= bytes.len() {
            return bytes[start..end].to_vec();
        }
    }
    bytes.strip_suffix(&[0]).unwrap_or(bytes).to_vec()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn files_cannot_fall_back_to_an_explorer_thumbnail_or_old_text() {
        let formats = requested_formats(vec![
            (13, "".into()),
            (8, "".into()),
            (0xc123, "PNG".into()),
            (0xc124, "FileGroupDescriptorW".into()),
        ]);
        assert_eq!(formats, [(0xc124, "FileGroupDescriptorW".into())]);
        let formats = requested_formats(vec![(8, "".into()), (0xc123, "PNG".into())]);
        assert_eq!(formats, [(0xc123, "PNG".into())]);
    }
    #[test]
    fn html_roundtrip() {
        let html = "<b>שלום 🐾</b>".as_bytes();
        assert_eq!(decode_html(&encode_html(html)), html);
    }
    #[test]
    fn invalid_offsets_are_bounded() {
        let html = b"StartFragment:99999999\r\nEndFragment:100000000\r\n";
        assert_eq!(decode_html(html), html);
    }
}
#[cfg(test)]
mod request_tests {
    use super::RequestGate;
    #[test]
    fn repeated_format_announcements_cannot_swap_data_responses() {
        let mut gate = RequestGate::default();
        gate.changed();
        assert!(gate.issue((13, String::new())));
        gate.changed();
        assert!(!gate.issue((0xc002, "Rich Text Format".into())));
        assert!(gate.waiting());
        assert!(gate.complete().is_none());
        assert!(gate.issue((0xc002, "Rich Text Format".into())));
        assert_eq!(gate.complete(), Some((0xc002, "Rich Text Format".into())));
        assert!(!gate.waiting());
    }
}
