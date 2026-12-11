//! Optional FNRDP desktop-control channel. Ordinary RDP peers keep standard
//! display/input negotiation. No discovery or device access runs while idle.
use crate::json::J;
use std::{
    ffi::c_void,
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
struct State {
    layout: J,
    revision: u64,
    capture: crate::pointer_mode::Capture,
    supported: bool,
    graphics: J,
}
impl Default for State {
    fn default() -> Self {
        Self {
            layout: J::Null,
            revision: 0,
            capture: crate::pointer_mode::Capture::default(),
            supported: false,
            graphics: J::Null,
        }
    }
}
fn route() -> &'static Mutex<Weak<Mutex<State>>> {
    static ROUTE: OnceLock<Mutex<Weak<Mutex<State>>>> = OnceLock::new();
    ROUTE.get_or_init(|| Mutex::new(Weak::new()))
}
fn desired() -> &'static Mutex<J> {
    static VALUE: OnceLock<Mutex<J>> = OnceLock::new();
    VALUE.get_or_init(|| Mutex::new(J::Null))
}
static RELATIVE: AtomicBool = AtomicBool::new(false);
pub fn relative_supported(enabled: bool) {
    RELATIVE.store(enabled, Ordering::Release);
}
pub(crate) fn can_send_relative() -> bool {
    RELATIVE.load(Ordering::Acquire)
}
pub fn layout(value: &J) {
    *desired().lock().unwrap() = value.clone();
    if let Some(state) = route().lock().unwrap().upgrade() {
        let mut state = state.lock().unwrap();
        if state.layout != *value {
            state.layout = value.clone();
            state.revision += 1;
        }
    }
}
pub fn capture(request: Option<bool>, release: bool) -> J {
    let Some(state) = route().lock().unwrap().upgrade() else {
        return J::obj([
            ("requested", false.into()),
            ("available", RELATIVE.load(Ordering::Acquire).into()),
        ]);
    };
    let mut s = state.lock().unwrap();
    if release {
        s.capture.release();
    }
    if let Some(request) = request {
        s.capture.request(request);
    }
    let supported = RELATIVE.load(Ordering::Acquire);
    J::obj([
        ("requested", (supported && s.capture.requested).into()),
        ("available", supported.into()),
        ("automatic", s.capture.automatic.into()),
    ])
}
pub fn graphics() -> J {
    route().lock().unwrap().upgrade().map_or(J::Null, |state| {
        let mut value = state.lock().unwrap().graphics.clone().map();
        for (key, v) in crate::native_graphics::client::status().map() {
            value.insert(key, v);
        }
        value.insert("deliveredOutputs".into(),crate::presentation::rates());
        J::Object(value)
    })
}
pub(crate) fn client(
    wire: crate::microphone::client::Wire,
    rx: std::sync::mpsc::Receiver<Vec<u8>>,
    stop: Arc<AtomicBool>,
) {
    let state = Arc::new(Mutex::new(State {
        layout: desired().lock().unwrap().clone(),
        ..State::default()
    }));
    *route().lock().unwrap() = Arc::downgrade(&state);
    let mut sent = u64::MAX;
    while !stop.load(Ordering::Acquire) {
        for _ in 0..32 {
            let Ok(bytes) = rx.try_recv() else {
                break;
            };
            let Some((kind, _, body)) = crate::microphone::parse(&bytes) else {
                continue;
            };
            if kind == 32 && body == b"FNRDP-control-1" {
                state.lock().unwrap().supported = true;
            } else if kind == 34
                && let Ok(status) = J::parse(body)
            {
                state.lock().unwrap().graphics = status;
            } else if kind == 35 && let Some(mode)=crate::pointer_mode::Mode::parse(body) {
                state.lock().unwrap().capture.update(mode);
            }
        }
        {
            let s = state.lock().unwrap();
            if s.supported
                && sent != s.revision
                && !matches!(s.layout, J::Null)
                && wire.send(33, 0, s.layout.encode().as_bytes())
            {
                sent = s.revision;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut s = state.lock().unwrap();
    s.capture=crate::pointer_mode::Capture::default();
    s.supported = false;
}
unsafe extern "C" {
    fn WTSVirtualChannelOpen(
        server: *mut c_void,
        session: u32,
        name: *const std::ffi::c_char,
    ) -> *mut c_void;
    fn WTSVirtualChannelClose(channel: *mut c_void) -> i32;
    fn WTSVirtualChannelRead(
        channel: *mut c_void,
        timeout: u32,
        buffer: *mut u8,
        size: u32,
        read: *mut u32,
    ) -> i32;
    fn WTSVirtualChannelWrite(
        channel: *mut c_void,
        buffer: *const u8,
        size: u32,
        written: *mut u32,
    ) -> i32;
}
pub struct Host {
    channel: *mut c_void,
    ready: bool,
    pointer:Option<crate::host::pointer_observer::Reader>,
    pointer_sent:Option<crate::pointer_mode::Mode>,
    status_sent: Status,
}
#[derive(Default)]
struct Status {
    last: Vec<u8>,
}
impl Status {
    fn update(&mut self, status: &J, mut write: impl FnMut(&[u8]) -> bool) {
        let encoded = status.encode();
        if encoded.as_bytes() == self.last {
            return;
        }
        let packet = crate::microphone::packet(34, 0, encoded.as_bytes());
        if packet.len() <= crate::microphone::MAX_PACKET && write(&packet) {
            self.last = encoded.into_bytes();
        }
    }
}
impl Host {
    pub fn status(&mut self, status: &J) {
        if !self.ready {
            return;
        }
        let channel = self.channel;
        self.status_sent.update(status, |bytes| {
            let mut written = 0;
            unsafe {
                WTSVirtualChannelWrite(
                    channel,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                    &mut written,
                ) != 0 && written as usize == bytes.len()
            }
        });
    }
    pub unsafe fn new(vcm: *mut c_void) -> Option<Self> {
        let channel = unsafe { WTSVirtualChannelOpen(vcm, u32::MAX, c"fnrdpct".as_ptr()) };
        (!channel.is_null()).then_some(Self {
            channel,
            ready: false,
            pointer:crate::host::desktop::wayland_socket().ok().map(|socket|crate::host::pointer_observer::Reader::new(&socket)),
            pointer_sent:None,
            status_sent: Status::default(),
        })
    }
    pub fn poll(&mut self) -> Option<J> {
        if !self.ready {
            let bytes = crate::microphone::packet(32, 0, b"FNRDP-control-1");
            let mut written = 0;
            self.ready = unsafe {
                WTSVirtualChannelWrite(
                    self.channel,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                    &mut written,
                )
            } != 0
                && written as usize == bytes.len();
        }
        if self.ready {
            let mode=self.pointer.as_mut().map_or_else(crate::pointer_mode::Mode::default,|reader|reader.poll());
            if self.pointer_sent!=Some(mode) {
                let bytes=crate::microphone::packet(35,0,&mode.encode());let mut written=0;
                if unsafe{WTSVirtualChannelWrite(self.channel,bytes.as_ptr(),bytes.len() as u32,&mut written)}!=0
                    && written as usize==bytes.len() {self.pointer_sent=Some(mode);}
            }
        }
        let mut latest = None;
        for _ in 0..8 {
            let mut length = 0;
            if unsafe {
                WTSVirtualChannelRead(self.channel, 0, std::ptr::null_mut(), 0, &mut length)
            } == 0
                || length == 0
            {
                break;
            }
            if length as usize > crate::microphone::MAX_PACKET {
                break;
            }
            let mut bytes = vec![0; length as usize];
            if unsafe {
                WTSVirtualChannelRead(self.channel, 0, bytes.as_mut_ptr(), length, &mut length)
            } == 0
            {
                break;
            }
            bytes.truncate(length as usize);
            if let Some((33, _, body)) = crate::microphone::parse(&bytes) {
                if let Ok(layout) = J::parse(body) {
                    latest = Some(layout);
                }
            }
        }
        latest
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            WTSVirtualChannelClose(self.channel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_status_is_retained_but_motion_and_idle_transitions_are_sent() {
        let mut status = Status::default();
        let idle = J::obj([("fps", 0.into()), ("frames", 123.into())]);
        let moving = J::obj([("fps", 60.into()), ("frames", 456.into())]);
        let mut packets = Vec::new();
        for next in [&idle, &idle, &idle, &moving, &moving, &idle, &idle] {
            status.update(next, |bytes| { packets.push(bytes.to_vec()); true });
        }
        assert_eq!(packets.len(), 3);
        for (bytes, expected) in packets.iter().zip([&idle, &moving, &idle]) {
            let (kind, id, body) = crate::microphone::parse(bytes).unwrap();
            assert_eq!((kind, id), (34, 0));
            assert_eq!(J::parse(body).unwrap(), *expected);
        }
    }

    #[test]
    fn failed_writes_are_retried_and_a_new_connection_gets_its_initial_status() {
        let value = J::obj([("reported", true.into())]);
        let mut status = Status::default();
        let mut sent = 0;
        status.update(&value, |_| false);
        status.update(&value, |_| { sent += 1; true });
        status.update(&value, |_| { sent += 1; true });
        assert_eq!(sent, 1);
        Status::default().update(&value, |_| { sent += 1; true });
        assert_eq!(sent, 2);
    }
}
