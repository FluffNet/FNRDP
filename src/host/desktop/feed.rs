//! Bounded, immutable capture references for overlapped GPU preparation.
use std::{collections::VecDeque,ffi::c_void,ptr,sync::{Condvar,Mutex,atomic::{AtomicBool,AtomicU64,Ordering}},time::Duration};
pub struct Sample {reference:usize,pub sequence:u64}
impl Sample {
    pub fn into_raw(self)->*mut c_void {std::mem::ManuallyDrop::new(self).reference as *mut c_void}
}
impl Clone for Sample {
    fn clone(&self)->Self {unsafe{super::gst_mini_object_ref(self.reference as *mut c_void);};Self{reference:self.reference,sequence:self.sequence}}
}
impl Drop for Sample {fn drop(&mut self){unsafe{super::gst_mini_object_unref(self.reference as *mut c_void);}}}
#[derive(Default)]
struct State {sequence:u64,frames:VecDeque<Sample>}
pub struct Feed {
    event:usize,
    state:Mutex<State>,
    changed:Condvar,
    prepared:AtomicBool,
    encoded:AtomicU64,
    pub width:u32,
    pub height:u32,
}
impl Feed {
    pub fn new(event:usize,width:u32,height:u32)->Self {Self{event,state:Mutex::default(),changed:Condvar::new(),prepared:AtomicBool::new(false),encoded:AtomicU64::new(0),width,height}}
    /// Retain an immutable copy of a capture sample.
    ///
    /// # Safety
    /// The caller must hold a live GStreamer sample reference for this call.
    pub unsafe fn offer(&self,sample:*mut c_void,retain:bool)->u64 {
        let mut state=self.state.lock().unwrap();state.sequence+=1;let sequence=state.sequence;
        if retain {
            unsafe{super::gst_mini_object_ref(sample);}
            state.frames.push_back(Sample{reference:sample as usize,sequence});
            while state.frames.len()>2 {state.frames.pop_front();}
            self.changed.notify_all();
        }
        sequence
    }
    pub fn next(&self,after:u64,stop:&AtomicBool)->Option<Sample> {
        let mut state=self.state.lock().unwrap();
        loop {
            if stop.load(Ordering::Acquire){return None;}
            if let Some(frame)=state.frames.iter().rev().find(|s|s.sequence>after && unsafe{super::dmabuf::sample_ready(s.reference as *mut c_void)}).or_else(||state.frames.back().filter(|s|s.sequence>after)) {return Some(frame.clone());}
            state=self.changed.wait_timeout(state,Duration::from_millis(10)).unwrap().0;
        }
    }
    pub fn wake(&self){let _guard=self.state.lock().unwrap();self.changed.notify_all();}
    pub fn request_latest(&self,after:u64) {
        let mut state=self.state.lock().unwrap();
        if after==0 || state.sequence>after {return;}
        if let Some(mut sample)=state.frames.back().cloned() {
            state.sequence+=1;sample.sequence=state.sequence;state.frames.push_back(sample);
            while state.frames.len()>2 {state.frames.pop_front();}
            self.changed.notify_all();
        }
    }
    pub fn encoded(&self,sequence:u64){self.encoded.fetch_max(sequence,Ordering::Release);}
    pub fn already_encoded(&self,sequence:u64)->bool{sequence<=self.encoded.load(Ordering::Acquire)}
    pub fn mark_prepared(&self,ready:bool) {
        self.prepared.store(ready,Ordering::Release);
        if ready {unsafe{super::SetEvent(self.event as *mut c_void);}}
    }
    pub fn prepared_sample(&self)->*mut c_void {
        if !self.prepared.load(Ordering::Acquire){return ptr::null_mut();}
        self.state.lock().unwrap().frames.back().map_or(ptr::null_mut(),|s|s.clone().into_raw())
    }
}
impl Drop for Feed {fn drop(&mut self){unsafe{super::CloseHandle(self.event as *mut c_void);}}}
