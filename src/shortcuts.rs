//! Compositor shortcut capture on Qt's GUI thread. No separate keyboard reader.
//! Qt still owns input delivery; Rust requests capture for its focused surface.
use crate::json::J;
#[cfg(target_os = "linux")]
mod native {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        ffi::{CStr, c_char, c_int, c_void},
        ptr,
    };
    #[repr(C)]
    struct Message {
        name: *const c_char,
        signature: *const c_char,
        types: *const *const Interface,
    }
    #[repr(C)]
    struct Interface {
        name: *const c_char,
        version: c_int,
        methods: c_int,
        requests: *const Message,
        events: c_int,
        signals: *const Message,
    }
    unsafe impl Sync for Message {}
    unsafe impl Sync for Interface {}
    #[link(name = "wayland-client")]
    unsafe extern "C" {
        static wl_registry_interface: Interface;
        static wl_surface_interface: Interface;
        static wl_seat_interface: Interface;
        fn wl_proxy_marshal_flags(
            proxy: *mut c_void,
            opcode: u32,
            interface: *const Interface,
            version: u32,
            flags: u32,
            ...
        ) -> *mut c_void;
        fn wl_proxy_add_listener(
            proxy: *mut c_void,
            listener: *const *const c_void,
            data: *mut c_void,
        ) -> c_int;
        fn wl_proxy_set_queue(proxy: *mut c_void, queue: *mut c_void);
        fn wl_proxy_destroy(proxy: *mut c_void);
        fn wl_display_create_queue(display: *mut c_void) -> *mut c_void;
        fn wl_display_roundtrip_queue(display: *mut c_void, queue: *mut c_void) -> c_int;
        fn wl_display_dispatch_queue_pending(display: *mut c_void, queue: *mut c_void) -> c_int;
        fn wl_display_flush(display: *mut c_void) -> c_int;
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
        fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
    }
    static DESTROY: Message = Message {
        name: c"destroy".as_ptr(),
        signature: c"".as_ptr(),
        types: ptr::null(),
    };
    static EVENTS: [Message; 2] = [
        Message {
            name: c"active".as_ptr(),
            signature: c"".as_ptr(),
            types: ptr::null(),
        },
        Message {
            name: c"inactive".as_ptr(),
            signature: c"".as_ptr(),
            types: ptr::null(),
        },
    ];
    static INHIBITOR: Interface = Interface {
        name: c"zwp_keyboard_shortcuts_inhibitor_v1".as_ptr(),
        version: 1,
        methods: 1,
        requests: &DESTROY,
        events: 2,
        signals: EVENTS.as_ptr(),
    };
    struct Types([*const Interface; 3]);
    unsafe impl Sync for Types {}
    static TYPES: Types = Types([
        &INHIBITOR,
        &raw const wl_surface_interface,
        &raw const wl_seat_interface,
    ]);
    static REQUESTS: [Message; 2] = [
        Message {
            name: c"destroy".as_ptr(),
            signature: c"".as_ptr(),
            types: ptr::null(),
        },
        Message {
            name: c"inhibit_shortcuts".as_ptr(),
            signature: c"noo".as_ptr(),
            types: TYPES.0.as_ptr(),
        },
    ];
    static MANAGER: Interface = Interface {
        name: c"zwp_keyboard_shortcuts_inhibit_manager_v1".as_ptr(),
        version: 1,
        methods: 2,
        requests: REQUESTS.as_ptr(),
        events: 0,
        signals: ptr::null(),
    };
    struct Listeners([*const c_void; 2]);
    unsafe impl Sync for Listeners {}
    static REGISTRY_LISTENER: Listeners =
        Listeners([global as *const c_void, removed as *const c_void]);
    static INHIBITOR_LISTENER: Listeners =
        Listeners([active as *const c_void, inactive as *const c_void]);
    #[derive(Default)]
    struct Events {
        manager: Cell<*mut c_void>,
        active: Cell<bool>,
    }
    #[derive(Default)]
    struct Capture {
        display: *mut c_void,
        queue: *mut c_void,
        manager: *mut c_void,
        inhibitor: *mut c_void,
        surface: *mut c_void,
        seat: *mut c_void,
        window: *mut c_void,
        active: bool,
        initialized: bool,
        wayland: bool,
        events: Box<Events>,
    }
    thread_local! { static STATE: RefCell<Box<Capture>> = RefCell::new(Box::default()); }
    unsafe fn symbol(name: &CStr) -> *mut c_void {
        unsafe { dlsym(ptr::null_mut(), name.as_ptr()) }
    }
    unsafe fn qt_pointer(object: *mut c_void, slot: usize) -> *mut c_void {
        if object.is_null() {
            return ptr::null_mut();
        }
        // QWaylandApplication revisions 1 and 2 both start with two destructor
        // slots, then display/compositor/seat. ResolveInterface validates the revision.
        unsafe {
            let vtable = *object.cast::<*const *const c_void>();
            let call: unsafe extern "C" fn(*mut c_void) -> *mut c_void =
                std::mem::transmute(*vtable.add(slot));
            call(object)
        }
    }
    unsafe fn focus() -> *mut c_void {
        let f = unsafe { symbol(c"_ZN15QGuiApplication11focusWindowEv") };
        if f.is_null() {
            return ptr::null_mut();
        }
        unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn() -> *mut c_void>(f)() }
    }
    unsafe fn interface(object: *mut c_void, window: bool) -> *mut c_void {
        let f = unsafe {
            symbol(if window {
                c"_ZNK7QWindow16resolveInterfaceEPKci"
            } else {
                c"_ZNK15QGuiApplication16resolveInterfaceEPKci"
            })
        };
        if f.is_null() || object.is_null() {
            return ptr::null_mut();
        }
        unsafe {
            let resolve = std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(*mut c_void, *const c_char, c_int) -> *mut c_void,
            >(f);
            if window {
                return resolve(object, c"QWaylandWindow".as_ptr(), 1);
            }
            let current = resolve(object, c"QWaylandApplication".as_ptr(), 2);
            if current.is_null() {
                resolve(object, c"QWaylandApplication".as_ptr(), 1)
            } else {
                current
            }
        }
    }
    unsafe extern "C" fn global(
        data: *mut c_void,
        registry: *mut c_void,
        name: u32,
        kind: *const c_char,
        _: u32,
    ) {
        unsafe {
            let s = &*data.cast::<Events>();
            if !kind.is_null()
                && CStr::from_ptr(kind) == c"zwp_keyboard_shortcuts_inhibit_manager_v1"
                && s.manager.get().is_null()
            {
                s.manager.set(wl_proxy_marshal_flags(
                    registry,
                    0,
                    &MANAGER,
                    1,
                    0,
                    name,
                    MANAGER.name,
                    1u32,
                    ptr::null::<c_void>(),
                ));
            }
        }
    }
    unsafe extern "C" fn removed(_: *mut c_void, _: *mut c_void, _: u32) {}
    unsafe extern "C" fn active(data: *mut c_void, _: *mut c_void) {
        unsafe {
            (*data.cast::<Events>()).active.set(true);
        }
    }
    unsafe extern "C" fn inactive(data: *mut c_void, _: *mut c_void) {
        unsafe {
            (*data.cast::<Events>()).active.set(false);
        }
    }
    impl Capture {
        unsafe fn initialize(&mut self) {
            if self.initialized {
                return;
            }
            self.initialized = true;
            unsafe {
                let app = symbol(c"_ZN16QCoreApplication4selfE");
                if app.is_null() {
                    return;
                }
                let native = interface(*app.cast::<*mut c_void>(), false);
                if std::env::var_os("FNRDP_TRACE").is_some() {
                    eprintln!("Rust shortcuts: Qt Wayland interface {}", !native.is_null());
                }
                if native.is_null() {
                    return;
                }
                self.wayland = true;
                self.display = qt_pointer(native, 2);
                self.seat = qt_pointer(native, 4);
                if self.display.is_null() || self.seat.is_null() {
                    return;
                }
                self.queue = wl_display_create_queue(self.display);
                if self.queue.is_null() {
                    return;
                }
                let registry = wl_proxy_marshal_flags(
                    self.display,
                    1,
                    &wl_registry_interface,
                    1,
                    0,
                    ptr::null::<c_void>(),
                );
                if registry.is_null() {
                    return;
                }
                wl_proxy_set_queue(registry, self.queue);
                wl_proxy_add_listener(
                    registry,
                    REGISTRY_LISTENER.0.as_ptr(),
                    (&*self.events as *const Events).cast_mut().cast(),
                );
                wl_display_roundtrip_queue(self.display, self.queue);
                self.manager = self.events.manager.get();
                if std::env::var_os("FNRDP_TRACE").is_some() {
                    eprintln!(
                        "Rust shortcuts: compositor support {}",
                        !self.manager.is_null()
                    );
                }
                wl_proxy_destroy(registry);
            }
        }
        unsafe fn release(&mut self) {
            unsafe {
                if !self.inhibitor.is_null() {
                    wl_proxy_marshal_flags(self.inhibitor, 0, ptr::null(), 1, 1);
                    wl_display_flush(self.display);
                    self.inhibitor = ptr::null_mut();
                } else if !self.window.is_null() && !self.wayland && focus() == self.window {
                    self.grab(false);
                }
            }
            self.surface = ptr::null_mut();
            self.window = ptr::null_mut();
            self.active = false;
            self.events.active.set(false);
        }
        unsafe fn grab(&mut self, enabled: bool) -> bool {
            let f = unsafe { symbol(c"_ZN7QWindow22setKeyboardGrabEnabledEb") };
            if f.is_null() || self.window.is_null() {
                return false;
            }
            unsafe {
                std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void, bool) -> bool>(
                    f,
                )(self.window, enabled)
            }
        }
        unsafe fn update(&mut self, enabled: bool) {
            unsafe {
                if !enabled {
                    self.release();
                    return;
                }
                self.initialize();
                let window = focus();
                if window.is_null() {
                    self.release();
                    return;
                }
                if !self.wayland {
                    if self.window != window {
                        self.release();
                        self.window = window;
                        self.active = self.grab(true);
                    }
                    return;
                }
                if self.manager.is_null() {
                    return;
                }
                let native = interface(window, true);
                // Qt's exported surface getter accepts its first native-interface
                // base. No Qt object fields or private offsets are read.
                let library = dlopen(c"libQt6WaylandClient.so.6".as_ptr(), 2 | 4);
                if library.is_null() {
                    return;
                }
                let f = dlsym(
                    library,
                    c"_ZNK15QtWaylandClient14QWaylandWindow9wlSurfaceEv".as_ptr(),
                );
                dlclose(library);
                if f.is_null() || native.is_null() {
                    return;
                }
                let surface = std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(*mut c_void) -> *mut c_void,
                >(f)(native);
                if surface.is_null() {
                    self.release();
                    return;
                }
                if self.surface != surface {
                    self.release();
                    self.surface = surface;
                    self.window = window;
                    self.inhibitor = wl_proxy_marshal_flags(
                        self.manager,
                        1,
                        &INHIBITOR,
                        1,
                        0,
                        ptr::null::<c_void>(),
                        surface,
                        self.seat,
                    );
                    if !self.inhibitor.is_null() {
                        wl_proxy_add_listener(
                            self.inhibitor,
                            INHIBITOR_LISTENER.0.as_ptr(),
                            (&*self.events as *const Events).cast_mut().cast(),
                        );
                        wl_display_roundtrip_queue(self.display, self.queue);
                    }
                } else {
                    wl_display_dispatch_queue_pending(self.display, self.queue);
                }
                self.active = self.events.active.get();
            }
        }
    }
    pub fn call(enabled: bool) -> J {
        STATE.with(|slot| {
            let mut s = slot.borrow_mut();
            unsafe {
                s.update(enabled);
            }
            J::obj([
                (
                    "available",
                    (!s.manager.is_null() || (!s.wayland && s.active)).into(),
                ),
                ("active", s.active.into()),
            ])
        })
    }
    pub(crate) fn pointer_binding() -> Option<(*mut c_void, *mut c_void, *mut c_void)> {
        STATE.with(|slot| {
            let mut s = slot.borrow_mut();
            unsafe {
                s.initialize();
                if !s.wayland || s.display.is_null() || s.seat.is_null() {
                    return None;
                }
                let native = interface(focus(), true);
                let library = dlopen(c"libQt6WaylandClient.so.6".as_ptr(), 2 | 4);
                if native.is_null() || library.is_null() {
                    return None;
                }
                let f = dlsym(
                    library,
                    c"_ZNK15QtWaylandClient14QWaylandWindow9wlSurfaceEv".as_ptr(),
                );
                dlclose(library);
                if f.is_null() {
                    return None;
                }
                let surface = std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(*mut c_void) -> *mut c_void,
                >(f)(native);
                (!surface.is_null()).then_some((s.display, s.seat, surface))
            }
        })
    }
}
#[cfg(target_os = "linux")]
pub(crate) use native::pointer_binding;
pub fn call(enabled: bool) -> J {
    #[cfg(target_os = "linux")]
    {
        native::call(enabled)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = enabled;
        J::obj([("available", false.into()), ("active", false.into())])
    }
}
