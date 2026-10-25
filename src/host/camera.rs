//! Standard MS-RDPECAM redirection, shared by MSTSC and native FreeRDP clients.
//! Each session owns its cameras. No device exists before authentication or
//! after disconnect; a local app must open a camera before capture starts.
pub(crate) mod access;
mod decoder;
mod provider;
use crate::rdp::abi::*;
use std::{
    collections::VecDeque,
    ffi::{CStr, CString, c_void},
    ptr,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
unsafe extern "C" {
    fn WaitForSingleObject(event: *mut c_void, timeout: u32) -> u32;
    fn cam_dev_enum_server_context_new(vcm: *mut c_void) -> *mut CamEnumerator;
    fn cam_dev_enum_server_context_free(context: *mut CamEnumerator);
    fn camera_device_server_context_new(vcm: *mut c_void) -> *mut CamDevice;
    fn camera_device_server_context_free(context: *mut CamDevice);
    fn strdup(text: *const std::ffi::c_char) -> *mut std::ffi::c_char;
}
const MAX_CAMERAS: usize = 4;
const MAX_SAMPLE: usize = 16 * 1024 * 1024;
enum Change {
    Added(String, String),
    Removed(String),
}
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Opening,
    Activating,
    Streams,
    Types,
    Idle,
    Starting,
    Streaming,
    Stopping,
    Failed,
}
struct Device {
    context: *mut CamDevice,
    name: String,
    label: String,
    phase: Phase,
    stream: u8,
    format: CamType,
    provider: Option<provider::Provider>,
    decoder: Option<decoder::Decoder>,
    outstanding: bool,
    requested: Instant,
    last_tick: Instant,
    phase_since: Instant,
}
impl Device {
    fn set_phase(&mut self, phase: Phase) {
        self.phase = phase;
        self.phase_since = Instant::now();
    }
}
fn choose_type(types: &[CamType]) -> Option<&CamType> {
    types.iter().filter(|f| usable(f)).min_by_key(|f| {
        (
            f.Width.saturating_mul(f.Height).abs_diff(640 * 480),
            30_000u64.saturating_sub(
                u64::from(f.FrameRateNumerator) * 1000 / u64::from(f.FrameRateDenominator),
            ),
            u32::from(f.Format != 1),
        )
    })
}
pub struct Channel {
    enumerator: *mut CamEnumerator,
    vcm: *mut c_void,
    context: *mut Context,
    // FreeRDP retains pointers to both the queue and each device across moves.
    #[allow(clippy::box_collection)]
    changes: Box<VecDeque<Change>>,
    #[allow(clippy::vec_box)]
    devices: Vec<Box<Device>>,
    opened: bool,
    failed: bool,
}
fn channel_name(s: &str) -> bool {
    (s.starts_with("RDCamera_Device_")
        || s.starts_with("usb-")
        || s.starts_with("platform:")
        || s.starts_with("pci-")
        || s.starts_with("PCI:"))
        && s != "RDCamera_Device_Enumerator"
        && s.len() < 256
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.:{}".contains(&b))
}
fn usable(f: &CamType) -> bool {
    (1..=7).contains(&f.Format)
        && f.Width >= 16
        && f.Height >= 16
        && f.Width <= 1920
        && f.Height <= 1080
        && f.Width % 2 == 0
        && f.Height % 2 == 0
        && f.FrameRateDenominator > 0
        && f.FrameRateNumerator > 0
        && f.FrameRateNumerator <= f.FrameRateDenominator.saturating_mul(30)
        && f.Flags & !3 == 0
}
unsafe extern "C" fn enumerator_assigned(_: *mut CamEnumerator, _: u32) -> i32 {
    1
}
unsafe extern "C" fn version(c: *mut CamEnumerator, p: *const CamVersionRequest) -> u32 {
    if p.is_null() || (*p).Header.Version < 1 {
        return 13;
    }
    let mut r: CamVersionResponse = zero();
    r.Header.Version = 1;
    r.Header.MessageId = 4;
    (*c).SelectVersionResponse.map_or(13, |send| send(c, &r))
}
unsafe fn name(p: *const std::ffi::c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let s = CStr::from_ptr(p).to_str().ok()?;
    channel_name(s).then(|| s.to_owned())
}
unsafe extern "C" fn added(c: *mut CamEnumerator, p: *const CamAdded) -> u32 {
    if p.is_null() {
        return 13;
    }
    let Some(name) = name((*p).VirtualChannelName) else {
        return 13;
    };
    let mut label = Vec::new();
    if !(*p).DeviceName.is_null() {
        for i in 0..256 {
            let v = *(*p).DeviceName.add(i);
            if v == 0 {
                break;
            }
            label.push(v);
        }
    }
    let label = String::from_utf16_lossy(&label)
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>();
    let changes = &mut *(*c).userdata.cast::<VecDeque<Change>>();
    if changes.len() < MAX_CAMERAS * 4 {
        changes.push_back(Change::Added(name, label));
    }
    0
}
unsafe extern "C" fn removed(c: *mut CamEnumerator, p: *const CamRemoved) -> u32 {
    if !p.is_null() {
        if let Some(name) = name((*p).VirtualChannelName) {
            let changes = &mut *(*c).userdata.cast::<VecDeque<Change>>();
            if changes.len() < MAX_CAMERAS * 4 {
                changes.push_back(Change::Removed(name));
            }
        }
    }
    0
}
unsafe fn device<'a>(c: *mut CamDevice) -> &'a mut Device {
    &mut *(*c).userdata.cast::<Device>()
}
unsafe extern "C" fn assigned(c: *mut CamDevice, _: u32) -> i32 {
    let d = device(c);
    d.set_phase(Phase::Activating);
    let p: CamActivate = zero();
    i32::from((*c).ActivateDeviceRequest.is_some_and(|f| f(c, &p) == 0))
}
unsafe extern "C" fn success(c: *mut CamDevice, _: *const CamSuccess) -> u32 {
    let d = device(c);
    match d.phase {
        Phase::Activating => {
            d.set_phase(Phase::Streams);
            let p: CamStreamsRequest = zero();
            if (*c).StreamListRequest.is_none_or(|f| f(c, &p) != 0) {
                d.set_phase(Phase::Failed);
            }
        }
        Phase::Starting => {
            d.set_phase(Phase::Streaming);
            d.outstanding = false;
        }
        Phase::Stopping => {
            d.set_phase(Phase::Idle);
            d.decoder.take();
            d.outstanding = false;
        }
        _ => {}
    }
    0
}
unsafe extern "C" fn error(c: *mut CamDevice, p: *const CamError) -> u32 {
    let d = device(c);
    eprintln!(
        "Camera {} rejected request: {}",
        d.label,
        if p.is_null() { -1 } else { (*p).ErrorCode }
    );
    d.set_phase(Phase::Failed);
    0
}
unsafe extern "C" fn streams(c: *mut CamDevice, p: *const CamStreams) -> u32 {
    if p.is_null() {
        return 13;
    }
    let d = device(c);
    if d.phase != Phase::Streams {
        return 0;
    }
    let streams = &(&(*p).StreamDescriptions)[..(*p).N_Descriptions as usize];
    let Some(i) = streams
        .iter()
        .position(|s| s.FrameSourceTypes & 1 != 0 && s.StreamCategory == 1)
    else {
        d.set_phase(Phase::Failed);
        return 0;
    };
    d.stream = i as u8;
    d.set_phase(Phase::Types);
    let mut req: CamTypesRequest = zero();
    req.StreamIndex = d.stream;
    if (*c).MediaTypeListRequest.is_none_or(|f| f(c, &req) != 0) {
        d.set_phase(Phase::Failed);
    }
    0
}
unsafe extern "C" fn types(c: *mut CamDevice, p: *const CamTypes) -> u32 {
    if p.is_null() || (*p).N_Descriptions > 4096 || (*p).MediaTypeDescriptions.is_null() {
        return 13;
    }
    let d = device(c);
    if d.phase != Phase::Types {
        return 0;
    }
    let types = std::slice::from_raw_parts((*p).MediaTypeDescriptions, (*p).N_Descriptions);
    let Some(f) = choose_type(types) else {
        d.set_phase(Phase::Failed);
        return 0;
    };
    ptr::copy_nonoverlapping(f, &mut d.format, 1);
    d.set_phase(Phase::Idle);
    // Publication and codec setup are deferred to poll, outside the callback.
    0
}
unsafe extern "C" fn sample(c: *mut CamDevice, p: *const CamSample) -> u32 {
    if p.is_null() || (*p).SampleSize > MAX_SAMPLE || ((*p).SampleSize > 0 && (*p).Sample.is_null())
    {
        return 13;
    }
    let d = device(c);
    if (*p).StreamIndex != d.stream {
        return 13;
    }
    d.outstanding = false;
    if d.phase == Phase::Streaming && (*p).SampleSize > 0 {
        if let Some(decoder) = &d.decoder {
            decoder.push(std::slice::from_raw_parts((*p).Sample, (*p).SampleSize));
        }
    }
    0
}
unsafe extern "C" fn sample_error(c: *mut CamDevice, _: *const CamSampleError) -> u32 {
    let d = device(c);
    d.outstanding = false;
    d.set_phase(Phase::Failed);
    0
}
// FreeRDP's external-thread camera Poll consumes an actual channel event;
// calling it speculatively reports a read error while the client is quiet.
unsafe fn channel_ready<T>(
    context: *mut T,
    handle: Option<unsafe extern "C" fn(*mut T, *mut *mut c_void) -> i32>,
) -> bool {
    let mut event = ptr::null_mut();
    match handle {
        Some(get) if get(context, &mut event) != 0 => {
            !event.is_null() && WaitForSingleObject(event, 0) == 0
        }
        _ => true, // One initial Poll creates the channel and its event.
    }
}
impl Channel {
    pub unsafe fn new(vcm: *mut c_void, context: *mut Context) -> Result<Self, String> {
        let e = cam_dev_enum_server_context_new(vcm);
        if e.is_null() {
            return Err("Cannot allocate camera enumerator".into());
        }
        let mut changes = Box::new(VecDeque::new());
        (*e).userdata = (&mut *changes as *mut VecDeque<Change>).cast();
        (*e).rdpcontext = context;
        (*e).ChannelIdAssigned = Some(enumerator_assigned);
        (*e).SelectVersionRequest = Some(version);
        (*e).DeviceAddedNotification = Some(added);
        (*e).DeviceRemovedNotification = Some(removed);
        let channel = Self {
            enumerator: e,
            vcm,
            context,
            changes,
            devices: vec![],
            opened: false,
            failed: false,
        };
        if (*e).Initialize.is_none_or(|f| f(e, 1) != 0) {
            return Err("Cannot initialize camera enumeration".into());
        }
        Ok(channel)
    }
    pub unsafe fn poll(&mut self, ready: bool) {
        if !ready || self.failed {
            return;
        }
        if !self.opened {
            self.opened = true;
            if (*self.enumerator)
                .Open
                .is_none_or(|f| f(self.enumerator) != 0)
            {
                self.failed = true;
                return;
            }
        }
        if channel_ready(self.enumerator, (*self.enumerator).ChannelHandle)
            && (*self.enumerator)
                .Poll
                .is_some_and(|f| f(self.enumerator) != 0)
        {
            self.failed = true;
            return;
        }
        while let Some(change) = self.changes.pop_front() {
            match change {
                Change::Removed(name) => self.devices.retain(|d| d.name != name),
                Change::Added(name, label) => {
                    if self.devices.len() >= MAX_CAMERAS
                        || self.devices.iter().any(|d| d.name == name)
                    {
                        continue;
                    }
                    let c = camera_device_server_context_new(self.vcm);
                    if c.is_null() {
                        continue;
                    }
                    let mut d = Box::new(Device {
                        context: c,
                        name: name.clone(),
                        label,
                        phase: Phase::Opening,
                        stream: 0,
                        format: zero(),
                        provider: None,
                        decoder: None,
                        outstanding: false,
                        requested: Instant::now(),
                        last_tick: Instant::now(),
                        phase_since: Instant::now(),
                    });
                    (*c).userdata = (&mut *d as *mut Device).cast();
                    (*c).virtualChannelName = strdup(CString::new(name).unwrap().as_ptr());
                    (*c).protocolVersion = 1;
                    (*c).rdpcontext = self.context;
                    (*c).ChannelIdAssigned = Some(assigned);
                    (*c).SuccessResponse = Some(success);
                    (*c).ErrorResponse = Some(error);
                    (*c).StreamListResponse = Some(streams);
                    (*c).MediaTypeListResponse = Some(types);
                    (*c).SampleResponse = Some(sample);
                    (*c).SampleErrorResponse = Some(sample_error);
                    if (*c).Initialize.is_none_or(|f| f(c, 1) != 0)
                        || (*c).Open.is_none_or(|f| f(c) != 0)
                    {
                        continue;
                    }
                    eprintln!("Redirected camera discovered: {}", d.label);
                    self.devices.push(d);
                }
            }
        }
        for d in &mut self.devices {
            let c = d.context;
            if !matches!(d.phase, Phase::Idle | Phase::Streaming | Phase::Failed)
                && d.phase_since.elapsed() > Duration::from_secs(10)
            {
                d.set_phase(Phase::Failed);
            }
            if channel_ready(c, (*c).ChannelHandle) && (*c).Poll.is_some_and(|f| f(c) != 0) {
                d.set_phase(Phase::Failed);
            }
            if d.phase == Phase::Failed {
                continue;
            }
            if d.phase == Phase::Idle && d.provider.is_none() {
                match provider::Provider::new(
                    &d.label,
                    d.format.Width,
                    d.format.Height,
                    d.format.FrameRateNumerator,
                    d.format.FrameRateDenominator,
                ) {
                    Ok(p) => {
                        d.provider = Some(p);
                        eprintln!(
                            "Redirected camera available: {} ({}x{}, {}/{}, format {})",
                            d.label,
                            d.format.Width,
                            d.format.Height,
                            d.format.FrameRateNumerator,
                            d.format.FrameRateDenominator,
                            d.format.Format
                        );
                    }
                    Err(e) => {
                        eprintln!("Camera: {e}");
                        d.set_phase(Phase::Failed);
                        continue;
                    }
                }
            }
            let Some(shared) = d.provider.as_ref().map(|p| p.shared.clone()) else {
                continue;
            };
            if shared.failed.load(Ordering::Acquire) {
                d.set_phase(Phase::Failed);
                continue;
            }
            let active = shared.active.load(Ordering::Acquire);
            if active && d.phase == Phase::Idle {
                match decoder::Decoder::new(&d.format, shared.clone()) {
                    Ok(decoder) => d.decoder = Some(decoder),
                    Err(e) => {
                        eprintln!("Camera: {e}");
                        d.set_phase(Phase::Failed);
                        continue;
                    }
                }
                let mut start: CamStart = zero();
                start.N_Infos = 1;
                start.StartStreamsInfo[0].StreamIndex = d.stream;
                ptr::copy_nonoverlapping(
                    &d.format,
                    &mut start.StartStreamsInfo[0].MediaTypeDescription,
                    1,
                );
                d.set_phase(Phase::Starting);
                if (*c).StartStreamsRequest.is_none_or(|f| f(c, &start) != 0) {
                    d.set_phase(Phase::Failed);
                }
            }
            if !active && d.phase == Phase::Streaming {
                d.set_phase(Phase::Stopping);
                let stop: CamStop = zero();
                if (*c).StopStreamsRequest.is_none_or(|f| f(c, &stop) != 0) {
                    d.set_phase(Phase::Failed);
                }
            }
            if d.outstanding && d.requested.elapsed() > Duration::from_secs(3) {
                eprintln!("Camera {} stopped replying", d.label);
                d.set_phase(Phase::Failed);
                continue;
            }
            let interval = Duration::from_secs_f64(
                d.format.FrameRateDenominator as f64 / d.format.FrameRateNumerator.max(1) as f64,
            );
            if active && d.phase == Phase::Streaming && d.last_tick.elapsed() >= interval {
                if let Some(p) = &d.provider {
                    p.tick();
                }
                d.last_tick = Instant::now();
                if !d.outstanding {
                    let mut req: CamSampleRequest = zero();
                    req.StreamIndex = d.stream;
                    d.outstanding = true;
                    d.requested = Instant::now();
                    if (*c).SampleRequest.is_none_or(|f| f(c, &req) != 0) {
                        d.set_phase(Phase::Failed);
                    }
                }
            }
        }
        // A failed decoder/peer must also close its DVC, stopping capture on
        // the client rather than leaving the camera active until disconnect.
        self.devices.retain(|d| d.phase != Phase::Failed);
    }
}
impl Drop for Device {
    fn drop(&mut self) {
        self.decoder.take();
        self.provider.take();
        unsafe {
            camera_device_server_context_free(self.context);
        }
    }
}
impl Drop for Channel {
    fn drop(&mut self) {
        self.devices.clear();
        unsafe {
            cam_dev_enum_server_context_free(self.enumerator);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn channel_names_cannot_alias_another_rdp_channel() {
        for s in [
            "ECHO",
            "RDCamera_Device_Enumerator",
            "platform:video0/../../other-channel",
            "AUDIO_PLAYBACK_DVC",
            "fnrdpgfx",
            "Microsoft::Windows::RDS::DisplayControl",
            "RDCamera_Device_0\\bad",
            "RDCamera_Device_0\n",
        ] {
            assert!(!channel_name(s));
        }
        assert!(channel_name("RDCamera_Device_0"));
        assert!(channel_name("usb-0000:00:14.0-3"));
        assert!(channel_name("platform:vivid-000"));
        assert!(channel_name("pci-0000:00:02.0"));
        assert!(channel_name("PCI:0000:00:02.0"));
    }
    #[test]
    fn a_one_fps_device_default_does_not_override_its_thirty_fps_mode() {
        let mut slow: CamType = zero();
        slow.Format = 1;
        slow.Width = 640;
        slow.Height = 480;
        slow.FrameRateNumerator = 1;
        slow.FrameRateDenominator = 1;
        let mut fast: CamType = zero();
        unsafe {
            ptr::copy_nonoverlapping(&slow, &mut fast, 1);
        }
        fast.FrameRateNumerator = 30;
        let types = [slow, fast];
        assert_eq!(choose_type(&types).unwrap().FrameRateNumerator, 30);
    }
    #[test]
    fn malformed_and_unbounded_camera_formats_are_rejected() {
        let mut f: CamType = zero();
        f.Format = 1;
        f.Width = 640;
        f.Height = 480;
        f.FrameRateNumerator = 30;
        f.FrameRateDenominator = 1;
        assert!(usable(&f));
        for (w, h, n, d) in [
            (u32::MAX, 480, 30, 1),
            (640, 0, 30, 1),
            (640, 480, 30, 0),
            (640, 480, 120, 1),
            (641, 480, 30, 1),
        ] {
            f.Width = w;
            f.Height = h;
            f.FrameRateNumerator = n;
            f.FrameRateDenominator = d;
            assert!(!usable(&f));
        }
    }
}
