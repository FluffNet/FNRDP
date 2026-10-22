//! Return retired codec-worker allocations after a connection ends. This runs
//! on teardown only, never on a frame, input event or periodic idle timer.
pub fn release_unused() {
    #[cfg(all(target_os="linux",target_env="gnu"))]
    unsafe {
        unsafe extern "C" {fn malloc_trim(pad:usize)->i32;}
        malloc_trim(0);
    }
}
