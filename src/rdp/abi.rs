//! System-library ABI. Every used struct field is checked against installed headers.
#![allow(non_snake_case, non_upper_case_globals, dead_code)]
use std::ffi::{c_char, c_void};
pub type HostFuseFiller =
    unsafe extern "C" fn(*mut c_void, *const c_char, *const HostStat, i64, u32) -> i32;
pub type VerifyChangedCertificate = unsafe extern "C" fn(
    *mut Instance,
    *const c_char,
    u16,
    *const c_char,
    *const c_char,
    *const c_char,
    *const c_char,
    *const c_char,
    *const c_char,
    *const c_char,
    u32,
) -> u32;
pub type MicrophoneInitialize = unsafe extern "C" fn(
    *mut c_void,
    *mut c_void,
    *mut c_void,
    *mut MicrophoneChannelDef,
    i32,
    u32,
    unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut c_void, u32),
) -> u32;
include!(concat!(env!("OUT_DIR"), "/rdp_abi.rs"));
pub fn zero<T>() -> T {
    // All generated ABI fields are integers, nullable pointers, or optional callbacks.
    unsafe { std::mem::zeroed() }
}
unsafe extern "C" {
    pub fn freerdp_get_disconnect_ultimatum(context: *const Context) -> i32;
    pub fn rdp_update_lock(update: *mut Update);
    pub fn rdp_update_unlock(update: *mut Update);
    pub fn freerdp_set_last_error_ex(
        context: *mut Context,
        code: u32,
        function: *const c_char,
        file: *const c_char,
        line: i32,
    );
    pub fn free(p: *mut c_void);
    pub fn freerdp_client_context_new(entry: *mut Entry) -> *mut Context;
    pub fn freerdp_client_context_free(context: *mut Context);
    pub fn freerdp_client_settings_parse_command_line(
        settings: *mut c_void,
        argc: i32,
        argv: *mut *mut c_char,
        allow_unknown: i32,
    ) -> i32;
    pub fn freerdp_connect(instance: *mut Instance) -> i32;
    pub fn freerdp_disconnect(instance: *mut Instance) -> i32;
    pub fn freerdp_abort_connect_context(context: *mut Context) -> i32;
    pub fn freerdp_shall_disconnect_context(context: *mut Context) -> i32;
    pub fn freerdp_get_event_handles(
        context: *mut Context,
        handles: *mut *mut c_void,
        count: u32,
    ) -> u32;
    pub fn freerdp_check_event_handles(context: *mut Context) -> i32;
    pub fn client_auto_reconnect_ex(
        instance: *mut Instance,
        check: Option<unsafe extern "C" fn(*mut Instance) -> i32>,
    ) -> i32;
    pub fn client_common_retry_dialog(
        instance: *mut Instance,
        what: *const c_char,
        current: usize,
        userarg: *mut c_void,
    ) -> isize;
    pub fn freerdp_get_last_error(context: *mut Context) -> u32;
    pub fn freerdp_error_info(instance: *mut Instance) -> u32;
    pub fn freerdp_get_last_error_string(code: u32) -> *const c_char;
    pub fn freerdp_get_last_error_name(code: u32) -> *const c_char;
    pub fn freerdp_settings_set_bool(settings: *mut c_void, key: u32, value: i32) -> i32;
    pub fn freerdp_settings_get_bool(settings: *const c_void, key: u32) -> i32;
    pub fn freerdp_settings_set_string(
        settings: *mut c_void,
        key: u32,
        value: *const c_char,
    ) -> i32;
    pub fn freerdp_settings_set_uint32(settings: *mut c_void, key: u32, value: u32) -> i32;
    pub fn freerdp_settings_set_uint16(settings: *mut c_void, key: u32, value: u16) -> i32;
    pub fn freerdp_settings_get_uint32(settings: *const c_void, key: u32) -> u32;
    pub fn freerdp_settings_get_string(settings: *const c_void, key: u32) -> *const c_char;
    pub fn freerdp_settings_get_pointer(settings: *const c_void, key: u32) -> *const c_void;
    pub fn freerdp_settings_set_monitor_def_array_sorted(
        settings: *mut c_void,
        monitors: *const Monitor,
        count: usize,
    ) -> i32;
    pub fn freerdp_performance_flags_make(settings: *mut c_void);
    pub fn gdi_init(instance: *mut Instance, format: u32) -> i32;
    pub fn gdi_free(instance: *mut Instance);
    pub fn gdi_resize(gdi: *mut Gdi, width: u32, height: u32) -> i32;
    pub fn graphics_register_pointer(graphics: *mut c_void, pointer: *const Pointer);
    pub fn freerdp_image_copy_from_pointer_data(
        dst: *mut u8,
        format: u32,
        stride: u32,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        xor: *const u8,
        xor_length: u32,
        and: *const u8,
        and_length: u32,
        bpp: u32,
        palette: *const Palette,
    ) -> i32;
    pub fn autodetect_get(context: *mut Context) -> *mut AutoDetect;
    pub fn freerdp_input_send_synchronize_event(input: *mut c_void, flags: u32) -> i32;
    pub fn freerdp_input_send_keyboard_event_ex(
        input: *mut c_void,
        down: i32,
        repeat: i32,
        scan: u32,
    ) -> i32;
    pub fn freerdp_input_send_unicode_keyboard_event(
        input: *mut c_void,
        flags: u16,
        code: u16,
    ) -> i32;
    pub fn freerdp_input_send_mouse_event(input: *mut c_void, flags: u16, x: u16, y: u16) -> i32;
    pub fn freerdp_input_send_rel_mouse_event(
        input: *mut c_void,
        flags: u16,
        x: i16,
        y: i16,
    ) -> i32;
    pub fn freerdp_input_send_extended_mouse_event(
        input: *mut c_void,
        flags: u16,
        x: u16,
        y: u16,
    ) -> i32;
    pub fn GetVirtualKeyCodeFromKeycode(key: u32, kind: u32) -> u32;
    pub fn GetVirtualScanCodeFromVirtualKeyCode(key: u32, kind: u32) -> u32;
    pub fn WaitForMultipleObjects(
        count: u32,
        handles: *const *mut c_void,
        all: i32,
        timeout: u32,
    ) -> u32;
    pub fn GetEventFileDescriptor(handle: *mut c_void) -> i32;
    pub fn getsockopt(fd: i32, level: i32, option: i32, data: *mut c_void, length: *mut u32)
    -> i32;
    pub fn PubSub_Subscribe(bus: *mut c_void, name: *const c_char, ...) -> i32;
    pub fn PubSub_Unsubscribe(bus: *mut c_void, name: *const c_char, ...) -> i32;
    pub fn freerdp_client_OnChannelConnectedEventHandler(
        context: *mut c_void,
        event: *const ChannelEvent,
    );
    pub fn freerdp_client_OnChannelDisconnectedEventHandler(
        context: *mut c_void,
        event: *const ChannelEvent,
    );
    pub fn freerdp_certificate_new_from_pem(pem: *const c_char) -> *mut c_void;
    pub fn freerdp_certificate_get_fingerprint(cert: *mut c_void) -> *mut c_char;
    pub fn freerdp_certificate_free(cert: *mut c_void);
    pub fn cliprdr_file_context_new(owner: *mut c_void) -> *mut c_void;
    pub fn cliprdr_file_context_free(file: *mut c_void);
    pub fn cliprdr_file_context_init(file: *mut c_void, clip: *mut Clip) -> i32;
    pub fn cliprdr_file_context_uninit(file: *mut c_void, clip: *mut Clip) -> i32;
    pub fn cliprdr_file_context_set_locally_available(file: *mut c_void, available: i32) -> i32;
    pub fn cliprdr_file_context_has_local_support(file: *mut c_void) -> i32;
    pub fn cliprdr_file_context_remote_set_flags(file: *mut c_void, flags: u32) -> i32;
    pub fn cliprdr_file_context_remote_get_flags(file: *mut c_void) -> u32;
    pub fn cliprdr_file_context_current_flags(file: *mut c_void) -> u32;
    pub fn cliprdr_file_context_notify_new_client_format_list(file: *mut c_void) -> i32;
    pub fn cliprdr_file_context_notify_new_server_format_list(file: *mut c_void) -> i32;
    pub fn cliprdr_file_context_update_client_data(
        file: *mut c_void,
        data: *const c_void,
        size: usize,
    ) -> i32;
    pub fn cliprdr_file_context_update_server_data(
        file: *mut c_void,
        clipboard: *mut c_void,
        data: *const u8,
        size: usize,
    ) -> i32;
    pub fn cliprdr_serialize_file_list_ex(
        flags: u32,
        array: *const FileDescriptor,
        count: u32,
        data: *mut *mut u8,
        size: *mut u32,
    ) -> u32;
    pub fn cliprdr_parse_file_list(
        data: *const u8,
        size: u32,
        array: *mut *mut FileDescriptor,
        count: *mut u32,
    ) -> u32;
    pub fn ClipboardCreate() -> *mut c_void;
    pub fn ClipboardDestroy(clipboard: *mut c_void);
    pub fn ClipboardEmpty(clipboard: *mut c_void) -> i32;
    pub fn ClipboardGetFormatId(clipboard: *mut c_void, name: *const c_char) -> u32;
    pub fn ClipboardGetData(clipboard: *mut c_void, format: u32, size: *mut u32) -> *mut c_void;
    pub fn ClipboardSetData(
        clipboard: *mut c_void,
        format: u32,
        data: *const c_void,
        size: u32,
    ) -> i32;
    pub fn ClipboardGetDelegate(clipboard: *mut c_void) -> *mut ClipboardDelegate;
    pub fn png_image_begin_read_from_memory(
        image: *mut PngImage,
        memory: *const c_void,
        size: usize,
    ) -> i32;
    pub fn png_image_finish_read(
        image: *mut PngImage,
        background: *const c_void,
        buffer: *mut c_void,
        stride: i32,
        colormap: *mut c_void,
    ) -> i32;
    pub fn png_image_write_to_memory(
        image: *mut PngImage,
        memory: *mut c_void,
        size: *mut usize,
        convert: i32,
        buffer: *const c_void,
        stride: i32,
        colormap: *const c_void,
    ) -> i32;
    pub fn png_image_free(image: *mut PngImage);
}
