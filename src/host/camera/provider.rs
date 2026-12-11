//! Per-user PipeWire camera. Capture is requested only while a consumer runs.
use crate::rdp::abi::*;
use std::{
    ffi::{CString, c_char, c_void},
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
#[link(name = "pipewire-0.3")]
unsafe extern "C" {
    fn pw_init(argc: *mut i32, argv: *mut *mut *mut c_char);
    fn pw_thread_loop_new(name: *const c_char, props: *const c_void) -> *mut c_void;
    fn pw_thread_loop_get_loop(loop_: *mut c_void) -> *mut c_void;
    fn pw_thread_loop_start(loop_: *mut c_void) -> i32;
    fn pw_thread_loop_stop(loop_: *mut c_void);
    fn pw_thread_loop_destroy(loop_: *mut c_void);
    fn pw_properties_new(key: *const c_char, ...) -> *mut c_void;
    fn pw_stream_new_simple(
        loop_: *mut c_void,
        name: *const c_char,
        props: *mut c_void,
        events: *const PwCursorEvents,
        data: *mut c_void,
    ) -> *mut c_void;
    fn pw_stream_connect(
        stream: *mut c_void,
        direction: u32,
        target: u32,
        flags: u32,
        params: *const *const c_void,
        count: u32,
    ) -> i32;
    fn pw_stream_update_params(
        stream: *mut c_void,
        params: *const *const c_void,
        count: u32,
    ) -> i32;
    fn pw_stream_dequeue_buffer(stream: *mut c_void) -> *mut PwCursorBuffer;
    fn pw_stream_queue_buffer(stream: *mut c_void, buffer: *mut PwCursorBuffer) -> i32;
    fn pw_stream_trigger_process(stream: *mut c_void) -> i32;
    fn pw_stream_destroy(stream: *mut c_void);
}
pub struct Shared {
    pub active: AtomicBool,
    pub failed: AtomicBool,
    pub latest: Mutex<Vec<u8>>,
}
struct State {
    stream: *mut c_void,
    shared: Arc<Shared>,
    width: u32,
    height: u32,
}
pub struct Provider {
    loop_: *mut c_void,
    stream: *mut c_void,
    _events: Box<PwCursorEvents>,
    _state: Box<State>,
    pub shared: Arc<Shared>,
}
fn pod(object: u32, id: u32, properties: &[(u32, u32, Vec<u32>)]) -> Vec<u64> {
    let mut w = vec![0, SPA_TYPE_Object, object, id];
    for (key, kind, value) in properties {
        w.extend([*key, 0, (value.len() * 4) as u32, *kind]);
        w.extend(value);
        if w.len() % 2 != 0 {
            w.push(0);
        }
    }
    w[0] = (w.len() * 4 - 8) as u32;
    w.chunks_exact(2)
        .map(|x| {
            u64::from_ne_bytes(
                [x[0].to_ne_bytes(), x[1].to_ne_bytes()]
                    .concat()
                    .try_into()
                    .unwrap(),
            )
        })
        .collect()
}
unsafe extern "C" fn changed(data: *mut c_void, _: i32, new: i32, _: *const c_char) {
    let s = unsafe { &*data.cast::<State>() };
    s.shared
        .active
        .store(new == PW_STREAM_STATE_STREAMING as i32, Ordering::Release);
    if new < 0 {
        s.shared.failed.store(true, Ordering::Release);
    }
}
unsafe extern "C" fn param(data: *mut c_void, id: u32, value: *const c_void) {
    if id != SPA_PARAM_Format || value.is_null() {
        return;
    }
    let s = unsafe { &*data.cast::<State>() };
    let p = pod(
        SPA_TYPE_OBJECT_ParamBuffers,
        SPA_PARAM_Buffers,
        &[
            (SPA_PARAM_BUFFERS_buffers, SPA_TYPE_Int, vec![4]),
            (SPA_PARAM_BUFFERS_blocks, SPA_TYPE_Int, vec![1]),
            (
                SPA_PARAM_BUFFERS_size,
                SPA_TYPE_Int,
                vec![s.width * s.height * 4],
            ),
            (SPA_PARAM_BUFFERS_stride, SPA_TYPE_Int, vec![s.width * 4]),
        ],
    );
    unsafe {
        pw_stream_update_params(s.stream, [p.as_ptr().cast()].as_ptr(), 1);
    }
}
unsafe extern "C" fn process(data: *mut c_void) {
    let s = unsafe { &*data.cast::<State>() };
    let b = unsafe { pw_stream_dequeue_buffer(s.stream) };
    if b.is_null() {
        return;
    }
    unsafe {
        let buffer = (*b).buffer;
        if !buffer.is_null() && (*buffer).n_datas == 1 && !(*buffer).datas.is_null() {
            let d = &mut *(*buffer).datas;
            let len = (s.width * s.height * 4) as usize;
            if !d.chunk.is_null() {
                (*d.chunk).size = 0;
            }
            if !d.data.is_null() && !d.chunk.is_null() && d.maxsize as usize >= len {
                if let Ok(frame) = s.shared.latest.try_lock() {
                    if frame.len() == len {
                        ptr::copy_nonoverlapping(frame.as_ptr(), d.data, len);
                        (*d.chunk).offset = 0;
                        (*d.chunk).size = len as u32;
                        (*d.chunk).stride = (s.width * 4) as i32;
                    }
                }
            }
        }
        pw_stream_queue_buffer(s.stream, b);
    }
}
impl Provider {
    pub fn new(label: &str, w: u32, h: u32, n: u32, d: u32) -> Result<Self, String> {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| unsafe { pw_init(ptr::null_mut(), ptr::null_mut()) });
        let label = CString::new(format!("FNRDP - {}", label.replace('\0', "")))
            .map_err(|e| e.to_string())?;
        unsafe {
            let loop_ = pw_thread_loop_new(c"FNRDP camera".as_ptr(), ptr::null());
            if loop_.is_null() {
                return Err("Cannot create camera loop".into());
            }
            let shared = Arc::new(Shared {
                active: AtomicBool::new(false),
                failed: AtomicBool::new(false),
                latest: Mutex::new(vec![0; (w * h * 4) as usize]),
            });
            let mut state = Box::new(State {
                stream: ptr::null_mut(),
                shared: shared.clone(),
                width: w,
                height: h,
            });
            let mut events: Box<PwCursorEvents> = Box::new(zero());
            events.version = 2;
            events.state_changed = Some(changed);
            events.param_changed = Some(param);
            events.process = Some(process);
            let props = pw_properties_new(
                c"media.class".as_ptr(),
                c"Video/Source".as_ptr(),
                c"media.role".as_ptr(),
                c"Camera".as_ptr(),
                c"media.type".as_ptr(),
                c"Video".as_ptr(),
                c"node.description".as_ptr(),
                label.as_ptr(),
                c"node.virtual".as_ptr(),
                c"true".as_ptr(),
                c"node.supports-request".as_ptr(),
                c"true".as_ptr(),
                ptr::null::<c_char>(),
            );
            let stream = pw_stream_new_simple(
                pw_thread_loop_get_loop(loop_),
                label.as_ptr(),
                props,
                &*events,
                (&mut *state as *mut State).cast(),
            );
            if stream.is_null() {
                pw_thread_loop_destroy(loop_);
                return Err("Cannot publish camera".into());
            }
            state.stream = stream;
            let provider = Self {
                loop_,
                stream,
                _events: events,
                _state: state,
                shared,
            };
            let p = pod(
                SPA_TYPE_OBJECT_Format,
                SPA_PARAM_EnumFormat,
                &[
                    (
                        SPA_FORMAT_mediaType,
                        SPA_TYPE_Id,
                        vec![SPA_MEDIA_TYPE_video],
                    ),
                    (
                        SPA_FORMAT_mediaSubtype,
                        SPA_TYPE_Id,
                        vec![SPA_MEDIA_SUBTYPE_raw],
                    ),
                    (
                        SPA_FORMAT_VIDEO_format,
                        SPA_TYPE_Id,
                        vec![SPA_VIDEO_FORMAT_BGRx],
                    ),
                    (SPA_FORMAT_VIDEO_size, SPA_TYPE_Rectangle, vec![w, h]),
                    (SPA_FORMAT_VIDEO_framerate, SPA_TYPE_Fraction, vec![n, d]),
                ],
            );
            if pw_stream_connect(
                stream,
                PW_DIRECTION_OUTPUT,
                u32::MAX,
                PW_STREAM_FLAG_DRIVER | PW_STREAM_FLAG_MAP_BUFFERS,
                [p.as_ptr().cast()].as_ptr(),
                1,
            ) < 0
                || pw_thread_loop_start(loop_) < 0
            {
                return Err("Cannot connect camera to PipeWire".into());
            }
            Ok(provider)
        }
    }
    pub fn tick(&self) {
        if self.shared.active.load(Ordering::Acquire) {
            unsafe {
                pw_stream_trigger_process(self.stream);
            }
        }
    }
}
impl Drop for Provider {
    fn drop(&mut self) {
        unsafe {
            pw_thread_loop_stop(self.loop_);
            pw_stream_destroy(self.stream);
            pw_thread_loop_destroy(self.loop_);
        }
    }
}
