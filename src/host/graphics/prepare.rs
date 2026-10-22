//! One prepared picture ahead of encoding, without an unbounded video queue.
use super::*;
use std::sync::{Arc,Condvar,Mutex,atomic::{AtomicBool,AtomicU64,Ordering}};
use crate::host::desktop::{dmabuf,feed::Feed};
pub(super) struct Prepared {pub pictures:gpu::ConvertedFrames,pub sequence:u64,pub conversion:Duration}
// Each AVFrame header has one owner. Its immutable GPU storage is published
// only after GL completion; FFmpeg's underlying buffer references are atomic.
unsafe impl Send for Prepared {}
struct Pool(*mut HostAvBuffer);
unsafe impl Send for Pool {}
impl Pool {fn pointer(&self)->*mut HostAvBuffer{self.0}}
impl Drop for Pool {fn drop(&mut self){unsafe{encoder::av_buffer_unref(&mut self.0);}}}
#[derive(Default)]
struct State {value:Option<Prepared>,failed:bool}
pub(super) struct Worker {
    source:Arc<Feed>,
    state:Arc<(Mutex<State>,Condvar)>,
    stop:Arc<AtomicBool>,
    received:AtomicU64,
    thread:Option<std::thread::JoinHandle<()>>,
}
impl Worker {
    pub fn uses_source(&self,source:&Arc<Feed>)->bool{Arc::ptr_eq(&self.source,source)}
    pub fn new(converter:gpu::Converter,frames:*mut HostAvBuffer,source:Arc<Feed>)->Option<Self> {
        let converter=converter.detach()?;
        let pool=Pool(unsafe{encoder::av_buffer_ref(frames)});if pool.pointer().is_null(){return None;}
        let state=Arc::new((Mutex::new(State::default()),Condvar::new()));
        let stop=Arc::new(AtomicBool::new(false));
        let (shared,stopping,feed)=(state.clone(),stop.clone(),source.clone());
        let thread=std::thread::Builder::new().name("fnrdp-prepare".into()).spawn(move || {
            let Some(mut converter)=converter.attach() else {
                shared.0.lock().unwrap().failed=true;shared.1.notify_all();feed.mark_prepared(true);return;
            };
            let mut sequence=0;
            while !stopping.load(Ordering::Acquire) {
                {
                    let mut output=shared.0.lock().unwrap();
                    while output.value.is_some() && !stopping.load(Ordering::Acquire) {output=shared.1.wait_timeout(output,Duration::from_millis(10)).unwrap().0;}
                }
                if stopping.load(Ordering::Acquire){break;}
                let Some(sample)=feed.next(sequence,&stopping) else {break;};
                sequence=sample.sequence;
                let reference=sample.into_raw();
                let image=unsafe {
                    let buffer=crate::host::desktop::gst_sample_get_buffer(reference);
                    dmabuf::Frame::new(reference,buffer,feed.width,feed.height)
                };
                let Some(image)=image else {
                    unsafe{crate::host::desktop::gst_mini_object_unref(reference);}
                    shared.0.lock().unwrap().failed=true;shared.1.notify_all();feed.mark_prepared(true);break;
                };
                let started=Instant::now();
                let pictures=unsafe {
                    if converter.import_capture(&image.image){converter.convert_images(pool.pointer(),2)}else{None}
                };
                // Conversion has finished reading RGB. Return the PipeWire
                // buffer before waiting for the media engine or network.
                drop(image);
                let mut output=shared.0.lock().unwrap();
                match pictures {
                    Some(pictures)=>output.value=Some(Prepared{pictures,sequence,conversion:started.elapsed()}),
                    None=>output.failed=true,
                }
                feed.mark_prepared(true);shared.1.notify_all();
                if output.failed {break;}
            }
            // Converter and its detached EGL context are destroyed here.
        }).ok()?;
        Some(Self{source,state,stop,received:AtomicU64::new(0),thread:Some(thread)})
    }
    pub fn receive(&self)->Option<Prepared> {
        let mut state=self.state.0.lock().unwrap();
        // An explicit redraw must also work while the compositor is idle.
        // Ordinary raw duplicates are filtered by the capture sequence gate.
        if state.value.is_none() && !state.failed {self.source.request_latest(self.received.load(Ordering::Acquire));}
        while state.value.is_none() && !state.failed {
            state=self.state.1.wait_timeout(state,Duration::from_millis(10)).unwrap().0;
        }
        let value=state.value.take();
        if let Some(value)=&value {self.received.store(value.sequence,Ordering::Release);self.source.encoded(value.sequence);}
        self.source.mark_prepared(false);self.state.1.notify_all();value
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true,Ordering::Release);self.source.wake();
        {let _guard=self.state.0.lock().unwrap();self.state.1.notify_all();}
        if let Some(thread)=self.thread.take(){let _=thread.join();}
        self.source.mark_prepared(false);
    }
}
