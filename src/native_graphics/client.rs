//! A public FreeRDP DVC plugin with a bounded decoder worker. Codec objects
//! never leave their owning thread; only immutable decoded pixels cross it.
use super::*;
use std::{
    ffi::{c_char, c_void},
    ptr,
    sync::{
        Arc, Mutex, OnceLock, Weak,
        mpsc::{self, SyncSender},
    },
    thread::JoinHandle,
    time::Instant,
};
struct State {
    ready: Arc<Ready>,
    channel: usize,
    write: Option<unsafe extern "C" fn(*mut HostDvcChannel, u32, *const u8, *mut c_void) -> u32>,
    enabled: bool,
    active: bool,
    frame: Option<Frame>,
    ready_at: Option<Instant>,
    presentation_wait_ms: f64,
    presented: u64,
    decode_ms: f64,
    queue_ms: f64,
    pending_timing: [f64; 2],
    ack_timing: [f64; 3],
    queued_updates: usize,
    queued_bytes: usize,
    frames: u64,
    decoder: String,
    hardware_decoding: bool,
    decoder_fallback: String,
    outputs: Vec<(Rect, Arc<Mutex<crate::cadence::OutputTiming>>)>,
}
// Keep the event alive across the owner's wait even if a channel is replaced.
// Publication and reset happen under the same state lock, avoiding lost wakes.
pub use crate::event::Ready;
pub fn ready(context: *mut Context) -> Option<Arc<Ready>> {
    Some(route(context as usize)?.lock().ok()?.ready.clone())
}
#[derive(Default)]
struct Recovery {
    blocked_generation: Option<u64>,
    retried_cpu: bool,
}
impl Recovery {
    fn accepts(&mut self, generation: Option<u64>) -> bool {
        if self.blocked_generation.is_some() && self.blocked_generation == generation {
            return false;
        }
        self.blocked_generation = None;
        true
    }
    fn request_cpu(&mut self, hardware: bool, generation: Option<u64>) -> bool {
        if !hardware || self.retried_cpu || generation.is_none() {
            return false;
        }
        self.retried_cpu = true;
        self.blocked_generation = generation;
        true
    }
}
impl State {
    fn clear_pending(&mut self) {
        self.frame = None;
        self.ready_at = None;
        unsafe { ResetEvent(self.ready.handle()) };
    }
    fn complete(&mut self, frame: Frame, ms: f64, queue_ms: f64) -> bool {
        if !self.enabled || self.channel == 0 {
            return false;
        }
        self.decode_ms = if self.frames == 0 {
            ms
        } else {
            self.decode_ms * 0.9 + ms * 0.1
        };
        self.frames += 1;
        crate::cadence::trace("decoded", frame.id as u64, ms, queue_ms);
        self.queue_ms = queue_ms;
        self.pending_timing = [self.decode_ms, queue_ms];
        self.decoder = frame.decoder.clone();
        self.hardware_decoding = frame.hardware;
        self.decoder_fallback = frame.fallback.clone();
        self.outputs=frame.images.iter().enumerate().filter_map(|(i,image)| Some((Rect {id:i as u32+1,x:image.x,y:image.y,w:image.width,h:image.height},image.timing.clone()?))).collect();
        self.active = true;
        self.ready_at.get_or_insert_with(Instant::now);
        self.frame = Some(frame);
        unsafe { SetEvent(self.ready.handle()) };
        true
    }
}
fn routes() -> &'static Mutex<BTreeMap<usize, Weak<Mutex<State>>>> {
    static R: OnceLock<Mutex<BTreeMap<usize, Weak<Mutex<State>>>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(BTreeMap::new()))
}
fn route(context: usize) -> Option<Arc<Mutex<State>>> {
    routes().lock().ok()?.get(&context)?.upgrade()
}
unsafe extern "C" {
    fn SetEvent(event: *mut c_void) -> i32;
    fn ResetEvent(event: *mut c_void) -> i32;
    fn freerdp_client_add_dynamic_channel(
        settings: *mut c_void,
        count: usize,
        args: *const *const c_char,
    ) -> i32;
}
pub unsafe fn register(settings: *mut c_void) -> bool {
    unsafe {
        if !decoder::Decoder::available()
            || std::env::var("FNRDP_NATIVE_CODEC").as_deref() == Ok("h264")
        {
            return true;
        }
        freerdp_client_add_dynamic_channel(settings, 1, [c"fnrdpgfx".as_ptr()].as_ptr()) != 0
    }
}
pub fn active(context: *mut Context) -> bool {
    route(context as usize).is_some_and(|s| s.lock().unwrap().active)
}
pub fn status() -> crate::json::J {
    use crate::json::J;
    let states = routes()
        .lock()
        .unwrap()
        .values()
        .filter_map(Weak::upgrade)
        .collect::<Vec<_>>();
    for state in states {
        let s = state.lock().unwrap();
        if s.active {
            return J::obj([
                ("decoder", s.decoder.clone().into()),
                ("hardwareDecoding", s.hardware_decoding.into()),
                ("decoderFallback", s.decoder_fallback.clone().into()),
                ("decodeMs", s.decode_ms.into()),
                ("decoderQueueMs", s.queue_ms.into()),
                ("queuedUpdates", s.queued_updates.into()),
                ("queuedBytes", s.queued_bytes.into()),
                ("decodedFrames", (s.frames as usize).into()),
                ("presentedFrames", (s.presented as usize).into()),
                ("presentationWaitMs", s.presentation_wait_ms.into()),
                ("outputs", J::Array(s.outputs.iter().map(|(rect,timing)| {
                    let timing=timing.lock().unwrap();let now=Instant::now();
                    J::obj([("x",(rect.x as usize).into()),("y",(rect.y as usize).into()),("width",(rect.w as usize).into()),("height",(rect.h as usize).into()),("decodedFps",timing.decoded.rate(now).into()),("presentedFps",timing.presented.rate(now).into()),("decodedIntervals",timing.decoded.intervals(now)),("presentedIntervals",timing.presented.intervals(now)),("decodedUpdates",(timing.decoded.total as usize).into()),("presentedUpdates",(timing.presented.total as usize).into())])
                }).collect())),
            ]);
        }
    }
    J::Null
}
/// Called only by the RDP owner after processing its channel events. Wait for
/// ResetGraphics to establish the matching GDI size before replacing pixels.
pub unsafe fn take_frame(context: *mut Context) -> Option<Frame> {
    unsafe {
        let state = route(context as usize)?;
        let mut s = state.lock().ok()?;
        ResetEvent(s.ready.handle());
        if !s.active {
            return None;
        }
        let f = s.frame.as_ref()?;
        let g = (*context).gdi.as_ref()?;
        if g.width != f.width as i32
            || g.height != f.height as i32
            || g.primary_buffer.is_null()
            || g.stride < f.width * 4
        {
            return None;
        }
        let frame = s.frame.take()?;
        crate::cadence::trace("publish", frame.id as u64, 0.0, 0.0);
        // This timing belongs to the frame transferred to the RDP owner. A
        // newer decode may complete before that owner sends its ACK.
        s.ack_timing = [s.pending_timing[0], s.pending_timing[1], 0.0];
        if let Some(at) = s.ready_at.take() {
            let ms = at.elapsed().as_secs_f64() * 1000.0;
            s.ack_timing[2] = ms;
            s.presentation_wait_ms = if s.presented == 0 {
                ms
            } else {
                s.presentation_wait_ms * 0.9 + ms * 0.1
            };
        }
        s.presented += 1;
        Some(frame)
    }
}
pub fn acknowledge(context: *mut Context, id: u32) {
    if let Some(state) = route(context as usize) {
        let s = state.lock().unwrap();
        let mut body = Vec::with_capacity(16);
        for ms in s.ack_timing {
            body.extend_from_slice(&((ms * 1000.0).clamp(0.0, u32::MAX as f64) as u32).to_le_bytes());
        }
        body.extend_from_slice(&(s.queued_updates as u32).to_le_bytes());
        let feedback = packet(ACK, id, &body);
        if crate::transport::native_feedback(context, &feedback) {
            crate::cadence::trace("tcp_ack", id as u64, 0.0, 0.0);
        }
        send(&s, &feedback);
    }
}
fn send(s: &State, bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.len() <= MAX_PACKET
        && s.channel != 0
        && s.write.is_some_and(|write| unsafe {
            write(
                s.channel as *mut HostDvcChannel,
                bytes.len() as u32,
                bytes.as_ptr(),
                ptr::null_mut(),
            ) == 0
        })
}
struct QueuedUpdate { bytes: Vec<u8>, received: Instant }
fn decode_queue()->(SyncSender<QueuedUpdate>,mpsc::Receiver<QueuedUpdate>) {
    // The worker can be descheduled before its next recv. Accommodate the
    // whole legal sender window without relying on one job already running.
    mpsc::sync_channel(MAX_IN_FLIGHT)
}
#[repr(C)]
struct Plugin {
    api: HostDvcPlugin,
    listener: HostDvcListenerCallback,
    manager: usize,
    handle: usize,
    context: usize,
}
#[repr(C)]
struct Callback {
    api: HostDvcCallback,
    state: Arc<Mutex<State>>,
    context: usize,
    queue: Option<SyncSender<QueuedUpdate>>,
    worker: Option<JoinHandle<()>>,
    codec: Codec,
    h264_fallback: bool,
}
pub unsafe extern "C" fn entry(ep: *mut HostDvcEntry) -> u32 {
    unsafe {
        if ep.is_null() {
            return 13;
        }
        let Some(get) = (*ep).GetRdpContext else {
            return 13;
        };
        let Some(register) = (*ep).RegisterPlugin else {
            return 13;
        };
        let mut p = Box::new(Plugin {
            api: zero(),
            listener: zero(),
            manager: 0,
            handle: 0,
            context: get(ep) as usize,
        });
        p.api.Initialize = Some(initialize);
        p.api.Terminated = Some(terminated);
        p.listener.OnNewChannelConnection = Some(connected);
        p.listener.pInterface = (&mut *p as *mut Plugin).cast();
        let p = Box::into_raw(p);
        let rc = register(ep, c"fnrdpgfx".as_ptr(), &mut (*p).api);
        if rc != 0 {
            drop(Box::from_raw(p));
        }
        rc
    }
}
unsafe extern "C" fn initialize(api: *mut HostDvcPlugin, manager: *mut HostDvcManager) -> u32 {
    unsafe {
        let p = &mut *api.cast::<Plugin>();
        if manager.is_null() {
            return 13;
        }
        let Some(create) = (*manager).CreateListener else {
            return 13;
        };
        let mut listener = ptr::null_mut();
        let result = create(manager, NAME.as_ptr(), 0, &mut p.listener, &mut listener);
        p.manager = manager as usize;
        p.handle = listener as usize;
        result
    }
}
unsafe extern "C" fn terminated(api: *mut HostDvcPlugin) -> u32 {
    unsafe {
        let p = Box::from_raw(api.cast::<Plugin>());
        if p.manager != 0 && p.handle != 0 {
            let manager = p.manager as *mut HostDvcManager;
            if let Some(destroy) = (*manager).DestroyListener {
                destroy(manager, p.handle as *mut HostDvcListener);
            }
        }
        0
    }
}
unsafe extern "C" fn connected(
    listener: *mut HostDvcListenerCallback,
    channel: *mut HostDvcChannel,
    _data: *mut u8,
    accept: *mut i32,
    output: *mut *mut HostDvcCallback,
) -> u32 {
    unsafe {
        if channel.is_null() || accept.is_null() || output.is_null() {
            return 13;
        }
        let p = &*(*listener).pInterface.cast::<Plugin>();
        let codec = decoder::preferred_codec();
        let h264_fallback = codec == Codec::Av1
            && decoder::Decoder::with_codec(64, 64, decoder::Preference::Gpu, Codec::H264Split).is_some();
        let Some(ready) = Ready::new() else {
            *accept = 0;
            return 0;
        };
        let state = Arc::new(Mutex::new(State {
            ready,
            channel: channel as usize,
            write: (*channel).Write,
            enabled: true,
            active: false,
            frame: None,
            ready_at: None,
            presentation_wait_ms: 0.0,
            presented: 0,
            decode_ms: 0.0,
            queue_ms: 0.0,
            pending_timing: [0.0; 2],
            ack_timing: [0.0; 3],
            queued_updates: 0,
            queued_bytes: 0,
            frames: 0,
            decoder: String::new(),
            hardware_decoding: false,
            decoder_fallback: String::new(),
            outputs: Vec::new(),
        }));
        let (tx, rx) = decode_queue();
        let worker_state = state.clone();
        let worker = std::thread::Builder::new()
            .name("fnrdp-av1-decode".into())
            .spawn(move || {
                let mut desktop = Desktop::new();
                let mut recovery = Recovery::default();
                let mut current_codec = codec;
                while let Ok(queued) = rx.recv() {
                    let queue_ms = queued.received.elapsed().as_secs_f64() * 1000.0;
                    let bytes = queued.bytes;
                    {
                        let mut s = worker_state.lock().unwrap();
                        s.queued_updates -= 1;
                        s.queued_bytes -= bytes.len();
                    }
                    let started = Instant::now();
                    let update = parse(&bytes).and_then(|(kind, id, body)| {
                        let next = Codec::from_kind(kind)?;
                        if next != current_codec {
                            if !(current_codec == Codec::Av1 && matches!(next,Codec::H264 | Codec::H264Split) && h264_fallback) {
                                return None;
                            }
                            current_codec = next;
                            recovery = Recovery::default();
                            desktop = Desktop::new();
                        }
                        Update::decode(body).map(|u| (id, u))
                    });
                    let generation = update.as_ref().map(|(_, u)| u.generation);
                    if !recovery.accepts(generation) {
                        continue;
                    }
                    let decoded = update.and_then(|(id, u)| desktop.decode_codec(id, u, current_codec));
                    let mut s = worker_state.lock().unwrap();
                    if s.channel == 0 {
                        break;
                    }
                    if !s.enabled {
                        continue;
                    }
                    if let Some(frame) = decoded {
                        let mut frame = frame;
                        if recovery.retried_cpu {
                            frame.fallback =
                                format!("GPU {} decoder failed; recovered using CPU", current_codec.name());
                        }
                        let ms = started.elapsed().as_secs_f64() * 1000.0;
                        s.complete(frame, ms, queue_ms);
                        #[cfg(test)]
                        if std::env::var("FNRDP_NATIVE_TEST_REJECT_AFTER")
                            .ok()
                            .and_then(|v| v.parse::<u64>().ok())
                            .is_some_and(|n| s.frames >= n)
                        {
                            s.enabled = false;
                            s.active = false;
                            s.clear_pending();
                            send(&s, &packet(REJECT, 0, b"Injected native handover test"));
                            eprintln!("NATIVE_TEST_REJECTED=true");
                        }
                    } else if recovery.request_cpu(desktop.uses_hardware(), generation) {
                        desktop = Desktop::with_preference(decoder::Preference::Cpu);
                        s.active = false;
                        s.clear_pending();
                        send(&s, &packet(RETRY_CPU, 0, &[]));
                    } else {
                        s.enabled = false;
                        s.active = false;
                        s.clear_pending();
                        let reason = format!("{} decode failed", current_codec.name());
                        send(&s, &packet(REJECT, 0, reason.as_bytes()));
                        break;
                    }
                }
            });
        let Ok(worker) = worker else {
            *accept = 0;
            return 0;
        };
        let mut callback = Box::new(Callback {
            api: zero(),
            state: state.clone(),
            context: p.context,
            queue: Some(tx),
            worker: Some(worker),
            codec,
            h264_fallback,
        });
        callback.api.OnDataReceived = Some(received);
        callback.api.OnOpen = Some(opened);
        callback.api.OnClose = Some(closed);
        routes()
            .lock()
            .unwrap()
            .insert(p.context, Arc::downgrade(&state));
        *output = Box::into_raw(callback).cast();
        *accept = 1;
        0
    }
}
unsafe extern "C" fn opened(api: *mut HostDvcCallback) -> u32 {
    unsafe {
        let c = &*api.cast::<Callback>();
        let s = c.state.lock().unwrap();
        let mut hello = if c.h264_fallback { AV1_H264_OFFER } else { c.codec.hello() }.to_vec();
        hello.extend_from_slice(flow::WINDOW_OFFER);
        if send(&s, &packet(HELLO, 0, &hello)) {
            0
        } else {
            13
        }
    }
}
unsafe extern "C" fn received(api: *mut HostDvcCallback, stream: *mut HostStream) -> u32 {
    unsafe {
        let c = &mut *api.cast::<Callback>();
        let Some(stream) = stream.as_ref() else {
            return 13;
        };
        let offset = stream.pointer.offset_from(stream.buffer);
        if offset < 0 {
            return 13;
        }
        let offset = offset as usize;
        let Some(len) = stream.length.checked_sub(offset) else {
            return 13;
        };
        if stream.pointer.is_null() || len > MAX_PACKET {
            return 13;
        }
        let bytes = std::slice::from_raw_parts(stream.pointer, len);
        let Some((kind, id, body)) = parse(bytes) else {
            return 13;
        };
        if kind == PROBE && body.is_empty() {
            let s = c.state.lock().unwrap();
            if s.enabled { send(&s, &packet(PROBE, id, &[])); }
            return 0;
        }
        if kind == STOP {
            let mut s = c.state.lock().unwrap();
            s.enabled = false;
            s.active = false;
            s.clear_pending();
            return 0;
        }
        if kind != c.codec.kind() && !(c.h264_fallback && matches!(kind,FRAME_H264 | FRAME_H264_SPLIT)) {
            return 13;
        }
        let mut s = c.state.lock().unwrap();
        if !s.enabled { return 0; }
        crate::cadence::trace("arrive", id as u64, len as f64, s.queued_updates as f64);
        // In addition to the frame bound, cap compressed allocations before
        // cloning untrusted channel data. Never discard predictive pictures to
        // catch up; backpressure acts at the host, before encoding.
        let accepted = s.queued_bytes.saturating_add(len) <= MAX_QUEUED_BYTES
            && c.queue.as_ref().is_some_and(|q| q.try_send(QueuedUpdate {
                bytes: bytes.to_vec(), received: Instant::now(),
            }).is_ok());
        if accepted {
            s.queued_updates += 1;
            s.queued_bytes += len;
        } else {
            s.enabled = false;
            s.active = false;
            s.clear_pending();
            send(&s, &packet(REJECT, 0, b"Native graphics decoder queue full"));
        }
        0
    }
}

unsafe extern "C" fn closed(api: *mut HostDvcCallback) -> u32 {
    unsafe {
        let mut c = Box::from_raw(api.cast::<Callback>());
        {
            let mut s = c.state.lock().unwrap();
            s.active = false;
            s.clear_pending();
            s.channel = 0;
        }
        c.queue.take();
        if let Some(worker) = c.worker.take() {
            let _ = worker.join();
        }
        let mut routes = routes().lock().unwrap();
        if routes
            .get(&c.context)
            .and_then(Weak::upgrade)
            .is_some_and(|s| Arc::ptr_eq(&s, &c.state))
        {
            routes.remove(&c.context);
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whole_sender_window_fits_when_decoder_has_not_been_scheduled() {
        let (tx,rx)=decode_queue();
        let window=MAX_IN_FLIGHT;
        let queued=|id| QueuedUpdate { bytes: vec![id], received: Instant::now() };
        for id in 0..window {assert!(tx.try_send(queued(id as u8)).is_ok());}
        assert!(matches!(tx.try_send(queued(99)),Err(mpsc::TrySendError::Full(_))));
        for id in 0..window {assert_eq!(rx.recv().unwrap().bytes,vec![id as u8]);}
        assert!(tx.try_send(queued(100)).is_ok());
    }
    #[test]
    fn presentation_transfers_pixels_once_and_resets_its_wake_without_changing_gdi() {
        let state = Arc::new(Mutex::new(State {
            ready: Ready::new().unwrap(),
            channel: 1,
            write: None,
            enabled: true,
            active: false,
            frame: None,
            ready_at: None,
            presentation_wait_ms: 0.0,
            presented: 0,
            decode_ms: 0.0,
            queue_ms: 0.0,
            pending_timing: [0.0; 2],
            ack_timing: [0.0; 3],
            queued_updates: 0,
            queued_bytes: 0,
            frames: 0,
            decoder: String::new(),
            hardware_decoding: false,
            decoder_fallback: String::new(),
            outputs: Vec::new(),
        }));
        let pixels = vec![1, 2, 3, 255];
        let address = pixels.as_ptr();
        state.lock().unwrap().complete(
            Frame {
                id: 9,
                width: 1,
                height: 1,
                images: vec![crate::presentation::Image {x:0,y:0,width:1,height:1,pixels:Arc::new(pixels),revision:crate::presentation::revision(),timing:None,gpu:None}],
                decoder: String::new(),
                hardware: false,
                fallback: String::new(),
            },
            1.0,
            4.0,
        );
        let mut compatibility = [91u8; 4];
        let mut gdi: Gdi = zero();
        gdi.width = 1;
        gdi.height = 1;
        gdi.stride = 4;
        gdi.primary_buffer = compatibility.as_mut_ptr();
        let mut context: Context = zero();
        context.gdi = &mut gdi;
        let context = &mut context as *mut Context;
        routes()
            .lock()
            .unwrap()
            .insert(context as usize, Arc::downgrade(&state));
        let wake = ready(context).unwrap();
        unsafe {
            assert_eq!(WaitForMultipleObjects(1, [wake.handle()].as_ptr(), 0, 0), 0);
            let frame = take_frame(context).unwrap();
            assert_eq!(state.lock().unwrap().ack_timing[..2], [1.0, 4.0]);
            // An ACK for the transferred frame must not use timing from the
            // next decode racing with the owner after publication.
            state.lock().unwrap().pending_timing = [90.0, 80.0];
            assert_eq!(state.lock().unwrap().ack_timing[..2], [1.0, 4.0]);
            assert_eq!(frame.images[0].pixels.as_ptr(), address);
            assert_eq!(frame.id, 9);
            assert_eq!(compatibility, [91; 4]);
            assert!(take_frame(context).is_none());
            assert_eq!(
                WaitForMultipleObjects(1, [wake.handle()].as_ptr(), 0, 0),
                258
            );
        }
        assert_eq!(state.lock().unwrap().presented, 1);
        routes().lock().unwrap().remove(&(context as usize));
    }
    #[test]
    fn cpu_recovery_discards_old_reference_frames_and_is_bounded() {
        let mut recovery = Recovery::default();
        assert!(!recovery.request_cpu(false, Some(10)));
        assert!(!recovery.request_cpu(true, None));
        assert!(recovery.request_cpu(true, Some(10)));
        assert!(!recovery.accepts(Some(10)));
        assert!(!recovery.accepts(Some(10)));
        assert!(recovery.accepts(Some(11)));
        assert!(!recovery.request_cpu(true, Some(11)));
        assert!(recovery.accepts(Some(11)));
    }
    #[test]
    fn fallback_or_close_cannot_be_undone_by_an_inflight_decode() {
        let mut s = State {
            ready: Ready::new().unwrap(),
            channel: 1,
            write: None,
            enabled: true,
            active: false,
            frame: None,
            ready_at: None,
            presentation_wait_ms: 0.0,
            presented: 0,
            decode_ms: 0.0,
            queue_ms: 0.0,
            pending_timing: [0.0; 2],
            ack_timing: [0.0; 3],
            queued_updates: 0,
            queued_bytes: 0,
            frames: 0,
            decoder: String::new(),
            hardware_decoding: false,
            decoder_fallback: String::new(),
            outputs: Vec::new(),
        };
        let frame = || Frame {
            id: 7,
            width: 1,
            height: 1,
            images: vec![crate::presentation::Image {x:0,y:0,width:1,height:1,pixels:Arc::new(vec![0;4]),revision:crate::presentation::revision(),timing:None,gpu:None}],
            decoder: "libdav1d (CPU)".into(),
            hardware: false,
            fallback: String::new(),
        };
        assert!(s.complete(frame(), 1.0, 0.0));
        assert_eq!(
            unsafe { WaitForMultipleObjects(1, [s.ready.handle()].as_ptr(), 0, 0) },
            0
        );
        // A retained wait handle remains valid after the state is dropped.
        let ready = s.ready.clone();
        s.enabled = false;
        s.active = false;
        s.frame = None;
        assert!(!s.complete(frame(), 2.0, 0.0));
        assert!(!s.active && s.frame.is_none());
        s.enabled = true;
        s.channel = 0;
        assert!(!s.complete(frame(), 2.0, 0.0));
        assert_eq!(s.frames, 1);
        drop(s);
        assert_ne!(
            unsafe { WaitForMultipleObjects(1, [ready.handle()].as_ptr(), 0, 0) },
            u32::MAX
        );
    }
}
