//! Clipboard channel negotiation, format sequencing, image/file streaming and drops.
use super::*;
const PNG: u32 = 0xc000;
const FILES: u32 = 0xc001;
pub unsafe extern "C" fn connected(context: *mut c_void, event: *const ChannelEvent) {
    unsafe {
        let ctx = context.cast::<Context>();
        let r = runtime(ctx);
        let event = &*event;
        if std::env::var_os("FNRDP_TRACE").is_some() {
            eprintln!("Rust channel: {}", text(event.name));
        }
        match text(event.name).as_str() {
            "cliprdr" => {
                let clip = event.pInterface.cast::<Clip>();
                (*r).clip = clip;
                (*clip).rdpcontext = ctx;
                if (*r).files.is_none() {
                    (*r).files = Some(files::Files::new(r.cast()));
                }
                if let Some(f) = &mut (*r).files {
                    f.attach(clip);
                }
                (*r).file_upload = (*clip).ServerFileContentsRequest;
                (*r).file_download = (*clip).ClientFileContentsRequest;
                (*clip).ServerFileContentsRequest = Some(upload);
                (*clip).ClientFileContentsRequest = Some(download);
                (*clip).MonitorReady = Some(ready);
                (*clip).ServerFormatList = Some(formats);
                (*clip).ServerFormatDataRequest = Some(request);
                (*clip).ServerFormatDataResponse = Some(response);
                (*clip).ServerCapabilities = Some(caps);
                (*clip).ServerFormatListResponse = Some(ack);
            }
            "Microsoft::Windows::RDS::DisplayControl" => {
                let disp = event.pInterface.cast::<Display>();
                (*r).display = disp;
                (*disp).custom = r.cast();
                (*disp).DisplayControlCaps = Some(display_caps);
            }
            _ => freerdp_client_OnChannelConnectedEventHandler(context, event),
        }
    }
}
pub unsafe extern "C" fn disconnected(context: *mut c_void, event: *const ChannelEvent) {
    unsafe {
        let ctx = context.cast::<Context>();
        let r = runtime(ctx);
        let event = &*event;
        match text(event.name).as_str() {
            "cliprdr" => {
                if let Some(f) = &mut (*r).files {
                    f.detach();
                }
                if !(*r).clip.is_null() {
                    (*(*r).clip).ClientFileContentsRequest = (*r).file_download;
                }
                (*r).clip = ptr::null_mut();
                // A drag belongs to one channel lifetime. Reconnecting may
                // republish its file clipboard, but must never repeat the drop.
                (*r).native_drop_request = None;
                (*r).native_drop = false;
                Runtime::event(r, "fileClipboard", [("available", false.into())]);
                Runtime::event(r, "clipboard", [("available", false.into())]);
                Runtime::policy(r, "clipboard-disconnect", []);
            }
            "Microsoft::Windows::RDS::DisplayControl" => {
                (*r).display = ptr::null_mut();
                Runtime::policy(r, "display-disconnect", []);
                Runtime::event(
                    r,
                    "display",
                    [("available", false.into()), ("count", 0.into())],
                );
            }
            _ => freerdp_client_OnChannelDisconnectedEventHandler(context, event),
        }
    }
}
unsafe extern "C" fn display_caps(disp: *mut Display, count: u32, a: u32, b: u32) -> u32 {
    unsafe {
        let r = (*disp).custom.cast::<Runtime>();
        Runtime::policy(
            r,
            "display-caps",
            [
                ("count", (count as i64).into()),
                ("a", (a as i64).into()),
                ("b", (b as i64).into()),
            ],
        );
        Runtime::event(
            r,
            "display",
            [
                ("available", (count > 0).into()),
                ("count", (count.min(16) as i64).into()),
            ],
        );
        0
    }
}
unsafe extern "C" fn upload(clip: *mut Clip, request: *const FileRequest) -> u32 {
    unsafe {
        let r = runtime((*clip).rdpcontext);
        if Runtime::policy(r, "clipboard-enabled", [])["enabled"].bool() {
            if let Some(send) = (*r).file_upload {
                return send(clip, request);
            }
        }
        let mut response: FileResponse = zero();
        response.common.msgType = CB_FILECONTENTS_RESPONSE as u16;
        response.common.msgFlags = CB_RESPONSE_FAIL as u16;
        response.common.dataLen = 4;
        response.streamId = (*request).streamId;
        (*clip)
            .ClientFileContentsResponse
            .map_or(ERROR_ACCESS_DENIED, |send| send(clip, &response))
    }
}
unsafe extern "C" fn download(clip: *mut Clip, request: *const FileRequest) -> u32 {
    unsafe {
        let r = runtime((*clip).rdpcontext);
        if Runtime::policy(r, "clipboard-enabled", [])["enabled"].bool() {
            if let Some(send) = (*r).file_download {
                return send(clip, request);
            }
        }
        ERROR_ACCESS_DENIED
    }
}
unsafe extern "C" fn caps(clip: *mut Clip, caps: *const ClipCaps) -> u32 {
    unsafe {
        let r = runtime((*clip).rdpcontext);
        if let Some(f) = &(*r).files {
            f.flags(0);
        }
        let caps = &*caps;
        let mut pointer = caps.capabilitySets.cast::<u8>();
        for _ in 0..caps.cCapabilitiesSets {
            let set = &*pointer.cast::<ClipGeneral>();
            let length = set.capabilitySetLength as usize;
            if length < 4 {
                return ERROR_INVALID_DATA;
            }
            if set.capabilitySetType == CB_CAPSTYPE_GENERAL as u16
                && length >= std::mem::size_of::<ClipGeneral>()
            {
                if let Some(f) = &(*r).files {
                    f.flags(set.generalFlags);
                }
            }
            pointer = pointer.add(length);
        }
        0
    }
}
unsafe extern "C" fn ack(clip: *mut Clip, ack: *const ClipAck) -> u32 {
    unsafe {
        let r = runtime((*clip).rdpcontext);
        let point = Runtime::policy(
            r,
            "clipboard-ack",
            [(
                "ok",
                ((*ack).common.msgFlags & CB_RESPONSE_OK as u16 != 0).into(),
            )],
        );
        if point["imageFallback"].bool()
            && !(*r).image_file_fallback
            && !(*r).local_image.pixels.is_empty()
            && (*r).local_files.arr().is_empty()
        {
            let png = (*r).local_image.encode(1);
            if let Some(urls) = (*r).files.as_mut().and_then(|f| f.image_fallback(&png)) {
                (*r).image_file_fallback = true;
                (*r).local_files = urls;
                Runtime::policy(r, "clipboard-local", []);
                if let Some(f) = &mut (*r).files {
                    f.prepare(&(*r).local_files);
                    f.local_changed();
                }
                Runtime::announce(r);
            }
        }
        if point.has("x") {
            if (*r).native_drop {
                return 0;
            }
            let input = (*(*clip).rdpcontext).input;
            let x = point["x"].int() as u16;
            let y = point["y"].int() as u16;
            for flags in [
                PTR_FLAGS_MOVE,
                PTR_FLAGS_DOWN | PTR_FLAGS_BUTTON1,
                PTR_FLAGS_BUTTON1,
            ] {
                freerdp_input_send_mouse_event(input, flags as u16, x, y);
            }
            for (code, down) in [
                (RDP_SCANCODE_LCONTROL, 1),
                (RDP_SCANCODE_KEY_V, 1),
                (RDP_SCANCODE_KEY_V, 0),
                (RDP_SCANCODE_LCONTROL, 0),
            ] {
                freerdp_input_send_keyboard_event_ex(input, down, 0, code);
            }
        }
        0
    }
}
unsafe extern "C" fn ready(clip: *mut Clip, _: *const c_void) -> u32 {
    unsafe {
        let r = runtime((*clip).rdpcontext);
        if std::env::var_os("FNRDP_TRACE").is_some() {
            eprintln!("Rust clipboard ready");
        }
        let mut general: ClipGeneral = zero();
        general.capabilitySetType = CB_CAPSTYPE_GENERAL as u16;
        general.capabilitySetLength = std::mem::size_of::<ClipGeneral>() as u16;
        general.version = CB_CAPS_VERSION_2;
        general.generalFlags =
            CB_USE_LONG_FORMAT_NAMES | (*r).files.as_ref().map_or(0, |f| f.caps());
        let mut caps: ClipCaps = zero();
        caps.common.msgType = CB_CLIP_CAPS as u16;
        caps.cCapabilitiesSets = 1;
        caps.capabilitySets = &mut general;
        let rc = (*clip)
            .ClientCapabilities
            .map_or(ERROR_INVALID_DATA, |send| send(clip, &caps));
        Runtime::event(
            r,
            "fileClipboard",
            [(
                "available",
                (general.generalFlags & CB_STREAM_FILECLIP_ENABLED != 0).into(),
            )],
        );
        Runtime::policy(r, "clipboard-ready", []);
        Runtime::event(r, "clipboard", [("available", (rc == 0).into())]);
        Runtime::announce(r);
        rc
    }
}
impl Runtime<'_> {
    pub(super) unsafe fn announce(this: *mut Self) {
        unsafe {
            if (*this).clip.is_null() {
                return;
            }
            let advertised = Runtime::policy(
                this,
                "clipboard-announce",
                [
                    (
                        "image",
                        (!(*this).image_file_fallback && !(*this).local_image.pixels.is_empty())
                            .into(),
                    ),
                    (
                        "files",
                        (!(*this).local_files.arr().is_empty()
                            && (*this)
                                .files
                                .as_ref()
                                .is_some_and(|f| f.caps() & CB_STREAM_FILECLIP_ENABLED != 0))
                        .into(),
                    ),
                ],
            );
            if !advertised["ready"].bool() {
                return;
            }
            let mut entries = advertised["formats"].arr().to_vec();
            if Runtime::policy(this, "clipboard-enabled", [])["enabled"].bool() {
                entries.push(J::obj([
                    ("id", (crate::drop_protocol::CAPABILITY_ID as i64).into()),
                    ("name", crate::drop_protocol::CAPABILITY.into()),
                ]));
                if (*this).native_drop_request.is_some() {
                    entries.push(J::obj([
                        ("id", (crate::drop_protocol::REQUEST_ID as i64).into()),
                        ("name", crate::drop_protocol::REQUEST.into()),
                    ]));
                }
            }
            if std::env::var_os("FNRDP_TRACE").is_some() {
                eprintln!("Rust clipboard announce: {}", advertised.encode());
            }
            let names = entries
                .iter()
                .map(|e| CString::new(e["name"].str()).unwrap())
                .collect::<Vec<_>>();
            let mut formats = entries
                .iter()
                .zip(names.iter())
                .map(|(e, n)| {
                    let mut f: ClipFormat = zero();
                    f.formatId = e["id"].int() as u32;
                    f.formatName = if n.as_bytes().is_empty() {
                        ptr::null_mut()
                    } else {
                        n.as_ptr().cast_mut()
                    };
                    f
                })
                .collect::<Vec<_>>();
            let mut list: ClipFormats = zero();
            list.common.msgType = CB_FORMAT_LIST as u16;
            list.numFormats = formats.len() as u32;
            list.formats = formats.as_mut_ptr();
            if (*(*this).clip)
                .ClientFormatList
                .is_none_or(|send| send((*this).clip, &list) != 0)
            {
                Runtime::policy(this, "clipboard-announce-failed", []);
            }
        }
    }
    unsafe fn request_next(this: *mut Self) -> u32 {
        unsafe {
            if (*this).clip.is_null() {
                return 0;
            }
            let next = Runtime::policy(this, "clipboard-request", []);
            if next.has("id") {
                let mut request: ClipRequest = zero();
                request.common.msgType = CB_FORMAT_DATA_REQUEST as u16;
                request.requestedFormatId = next["id"].int() as u32;
                let rc = (*(*this).clip)
                    .ClientFormatDataRequest
                    .map_or(ERROR_INVALID_DATA, |send| send((*this).clip, &request));
                if rc != 0 {
                    Runtime::policy(this, "clipboard-response", []);
                }
                return rc;
            }
            if next["complete"].bool() {
                (*this).text_echo.delivered(
                    (*this).remote_text.as_deref(),
                    (*this).remote_image.pixels.is_empty() && (*this).remote_files.is_empty(),
                );
                if std::env::var_os("FNRDP_TRACE").is_some() {
                    eprintln!(
                        "Rust clipboard delivery: text {} bytes",
                        (*this).remote_text.as_ref().map_or(0, String::len)
                    );
                }
                Runtime::emit(
                    this,
                    J::obj([
                        ("event", "remoteClipboard".into()),
                        (
                            "text",
                            (*this)
                                .remote_text
                                .as_ref()
                                .map_or(J::Null, |s| s.clone().into()),
                        ),
                        ("width", (*this).remote_image.width.into()),
                        ("height", (*this).remote_image.height.into()),
                        (
                            "files",
                            J::Array(
                                (*this)
                                    .remote_files
                                    .iter()
                                    .map(|s| s.clone().into())
                                    .collect(),
                            ),
                        ),
                    ]),
                    &(*this).remote_image.pixels,
                );
                (*this).remote_text = None;
                (*this).remote_image = Image::default();
                (*this).remote_files.clear();
            }
            0
        }
    }
}
unsafe extern "C" fn formats(clip: *mut Clip, list: *const ClipFormats) -> u32 {
    unsafe {
        let mut ack: ClipAck = zero();
        ack.common.msgType = CB_FORMAT_LIST_RESPONSE as u16;
        ack.common.msgFlags = CB_RESPONSE_OK as u16;
        let rc = (*clip)
            .ClientFormatListResponse
            .map_or(ERROR_INVALID_DATA, |send| send(clip, &ack));
        if rc != 0 {
            return rc;
        }
        let r = runtime((*clip).rdpcontext);
        // A capability-only reply is control traffic, not a new clipboard owner.
        if (*list).numFormats == 1
            && !(*list).formats.is_null()
            && text((*(*list).formats).formatName) == crate::drop_protocol::CAPABILITY
        {
            (*r).native_drop = true;
            eprintln!("FNRDP native file drops negotiated");
            return 0;
        }
        (*r).remote_text = None;
        (*r).remote_image = Image::default();
        (*r).remote_files.clear();
        if let Some(f) = &(*r).files {
            f.remote_changed();
        }
        let list = &*list;
        if list.numFormats > 10000 || (list.numFormats > 0 && list.formats.is_null()) {
            return ERROR_INVALID_DATA;
        }
        let entries = if list.numFormats == 0 {
            vec![]
        } else {
            std::slice::from_raw_parts(list.formats, list.numFormats as usize)
                .iter()
                .map(|f| {
                    J::obj([
                        ("id", (f.formatId as i64).into()),
                        ("name", text(f.formatName).into()),
                    ])
                })
                .collect()
        };
        Runtime::policy(
            r,
            "clipboard-remote",
            [
                ("formats", J::Array(entries)),
                (
                    "files",
                    (*r).files
                        .as_ref()
                        .is_some_and(|f| f.receive_available())
                        .into(),
                ),
            ],
        );
        if list.numFormats == 0 && Runtime::policy(r, "clipboard-enabled", [])["enabled"].bool() {
            Runtime::event(r, "remoteClipboard", []);
        }
        Runtime::request_next(r)
    }
}
unsafe extern "C" fn request(clip: *mut Clip, request: *const ClipRequest) -> u32 {
    unsafe {
        let r = runtime((*clip).rdpcontext);
        let format = (*request).requestedFormatId;
        if std::env::var_os("FNRDP_TRACE").is_some() {
            eprintln!("Rust local clipboard request {format}");
        }
        let data = if !Runtime::policy(r, "clipboard-enabled", [])["enabled"].bool() {
            vec![]
        } else if format == crate::drop_protocol::REQUEST_ID {
            (*r).native_drop_request
                .take()
                .and_then(|(x, y)| crate::drop_protocol::encode(x, y))
                .unwrap_or_default()
        } else if format == crate::drop_protocol::CAPABILITY_ID {
            1u32.to_le_bytes().to_vec()
        } else if format == FILES {
            (*r).files
                .as_mut()
                .map_or_else(Vec::new, |f| f.descriptors(&(*r).local_files))
        } else if format == PNG || format == 8 {
            (*r).local_image.encode(if format == 8 { 2 } else { 1 })
        } else if format == 13 {
            crate::clipboard::encode_text(&(*r).local_text)
        } else {
            vec![]
        };
        let mut response: ClipResponse = zero();
        response.common.msgType = CB_FORMAT_DATA_RESPONSE as u16;
        response.common.msgFlags = if data.is_empty() {
            CB_RESPONSE_FAIL
        } else {
            CB_RESPONSE_OK
        } as u16;
        response.common.dataLen = data.len() as u32;
        response.requestedFormatData = data.as_ptr();
        (*clip)
            .ClientFormatDataResponse
            .map_or(ERROR_INVALID_DATA, |send| send(clip, &response))
    }
}
unsafe extern "C" fn response(clip: *mut Clip, response: *const ClipResponse) -> u32 {
    unsafe {
        let r = runtime((*clip).rdpcontext);
        let reply = Runtime::policy(r, "clipboard-response", []);
        let response = &*response;
        if std::env::var_os("FNRDP_TRACE").is_some() {
            eprintln!(
                "Rust remote clipboard response: {} bytes, flags {}, kind {}",
                response.common.dataLen,
                response.common.msgFlags,
                reply.encode()
            );
        }
        if reply.has("kind")
            && response.common.msgFlags & CB_RESPONSE_OK as u16 != 0
            && !response.requestedFormatData.is_null()
            && (reply["kind"].int() == 4
                || response.common.dataLen as usize <= crate::clipboard::MAX_IMAGE)
        {
            let kind = reply["kind"].int() as i32;
            let data = std::slice::from_raw_parts(
                response.requestedFormatData,
                response.common.dataLen as usize,
            );
            let success = if kind == 0 {
                (*r).remote_text = crate::clipboard::decode_text(data);
                (*r).remote_text.is_some()
            } else if kind == 4 {
                (*r).remote_files = (*r)
                    .files
                    .as_mut()
                    .map_or_else(Vec::new, |f| f.receive(data));
                !(*r).remote_files.is_empty()
            } else {
                (*r).remote_image = Image::decode(data, kind);
                !(*r).remote_image.pixels.is_empty()
            };
            Runtime::policy(
                r,
                "clipboard-received",
                [("kind", kind.into()), ("success", success.into())],
            );
        }
        Runtime::request_next(r)
    }
}
