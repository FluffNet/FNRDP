//! Rust entry point and Qt resource registration. Qt owns the GUI adapter.
#![no_std]
use core::ffi::{c_char, c_int};

static RESOURCE: &[u8] = include_bytes!(env!("FNRDP_QML_RCC"));
const fn word(offset: usize) -> usize {
    u32::from_be_bytes([
        RESOURCE[offset],
        RESOURCE[offset + 1],
        RESOURCE[offset + 2],
        RESOURCE[offset + 3],
    ]) as usize
}
const VERSION: c_int = word(4) as c_int;
const TREE: usize = word(8);
const DATA: usize = word(12);
const NAMES: usize = word(16);
const _: () = assert!(
    RESOURCE.len() >= 24
        && TREE < RESOURCE.len()
        && DATA < RESOURCE.len()
        && NAMES < RESOURCE.len()
        && VERSION == 3
);

unsafe extern "C" {
    #[link_name = "_Z21qRegisterResourceDataiPKhS0_S0_"]
    fn register(version: c_int, tree: *const u8, names: *const u8, data: *const u8) -> bool;
    #[link_name = "_Z23qUnregisterResourceDataiPKhS0_S0_"]
    fn unregister(version: c_int, tree: *const u8, names: *const u8, data: *const u8) -> bool;
    fn fnrdp_qt_main(argc: c_int, argv: *mut *mut c_char) -> c_int;
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn main(argc: c_int, argv: *mut *mut c_char) -> c_int {
    unsafe {
        let tree = RESOURCE.as_ptr().add(TREE);
        let names = RESOURCE.as_ptr().add(NAMES);
        let data = RESOURCE.as_ptr().add(DATA);
        if !register(VERSION, tree, names, data) {
            return 1;
        }
        let result = fnrdp_qt_main(argc, argv);
        unregister(VERSION, tree, names, data);
        result
    }
}
