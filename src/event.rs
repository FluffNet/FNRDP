//! Refcounted wait handle shared by asynchronous producers and a session loop.
use std::{ffi::{c_char,c_void},ptr,sync::Arc};
unsafe extern "C" {
    fn CreateEventA(attributes:*mut c_void,manual:i32,initial:i32,name:*const c_char)->*mut c_void;
    fn SetEvent(handle:*mut c_void)->i32;
    fn ResetEvent(handle:*mut c_void)->i32;
    fn CloseHandle(handle:*mut c_void)->i32;
}
pub struct Ready(usize);
impl Ready {
    pub fn new()->Option<Arc<Self>> {
        let handle=unsafe{CreateEventA(ptr::null_mut(),1,0,ptr::null())};
        (!handle.is_null()).then(||Arc::new(Self(handle as usize)))
    }
    pub fn handle(&self)->*mut c_void {self.0 as *mut c_void}
    pub fn signal(&self){unsafe{SetEvent(self.handle());}}
    pub fn reset(&self){unsafe{ResetEvent(self.handle());}}
}
impl Drop for Ready {fn drop(&mut self){unsafe{CloseHandle(self.handle());}}}
