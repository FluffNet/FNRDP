//! Compositor-owned client pointer lock. Only the GUI thread touches Wayland.
//! Release destroys the lock immediately, including its persistent lifetime.
use crate::json::J;
#[cfg(target_os = "linux")]
mod native {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        ffi::{CStr, c_char, c_void},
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
        version: i32,
        methods: i32,
        requests: *const Message,
        events: i32,
        signals: *const Message,
    }
    unsafe impl Sync for Message {}
    unsafe impl Sync for Interface {}
    struct Types([*const Interface; 5]);
    unsafe impl Sync for Types {}
    struct Listeners<const N: usize>([*const c_void; N]);
    unsafe impl<const N: usize> Sync for Listeners<N> {}
    const fn message(
        name: &'static CStr,
        signature: &'static CStr,
        types: *const *const Interface,
    ) -> Message {
        Message {
            name: name.as_ptr(),
            signature: signature.as_ptr(),
            types,
        }
    }
    #[link(name = "wayland-client")]
    unsafe extern "C" {
        static wl_registry_interface: Interface;
        static wl_pointer_interface: Interface;
        static wl_surface_interface: Interface;
        static wl_region_interface: Interface;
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
        ) -> i32;
        fn wl_proxy_set_queue(proxy: *mut c_void, queue: *mut c_void);
        fn wl_proxy_destroy(proxy: *mut c_void);
        fn wl_proxy_get_version(proxy: *mut c_void) -> u32;
        fn wl_proxy_add_dispatcher(
            proxy: *mut c_void,
            dispatcher: unsafe extern "C" fn(
                *const c_void,
                *mut c_void,
                u32,
                *const c_void,
                *mut c_void,
            ) -> i32,
            implementation: *const c_void,
            data: *mut c_void,
        ) -> i32;
        fn wl_display_create_queue(display: *mut c_void) -> *mut c_void;
        fn wl_display_roundtrip_queue(display: *mut c_void, queue: *mut c_void) -> i32;
        fn wl_display_dispatch_queue_pending(display: *mut c_void, queue: *mut c_void) -> i32;
        fn wl_display_flush(display: *mut c_void) -> i32;
    }
    static DESTROY: Message = message(c"destroy", c"", ptr::null());
    static LOCK_EVENTS: [Message; 2] = [
        message(c"locked", c"", ptr::null()),
        message(c"unlocked", c"", ptr::null()),
    ];
    static LOCK_REQUESTS: [Message; 3] = [
        message(c"destroy", c"", ptr::null()),
        message(c"set_cursor_position_hint", c"ff", ptr::null()),
        message(c"set_region", c"?o", ptr::null()),
    ];
    static LOCK: Interface = Interface {
        name: c"zwp_locked_pointer_v1".as_ptr(),
        version: 1,
        methods: 3,
        requests: LOCK_REQUESTS.as_ptr(),
        events: 2,
        signals: LOCK_EVENTS.as_ptr(),
    };
    static LOCK_TYPES: Types = Types([
        &LOCK,
        &raw const wl_surface_interface,
        &raw const wl_pointer_interface,
        &raw const wl_region_interface,
        ptr::null(),
    ]);
    static CONSTRAINT_REQUESTS: [Message; 2] = [
        message(c"destroy", c"", ptr::null()),
        message(c"lock_pointer", c"noo?ou", LOCK_TYPES.0.as_ptr()),
    ];
    // We only issue the first two requests of this version-1 interface.
    static CONSTRAINTS: Interface = Interface {
        name: c"zwp_pointer_constraints_v1".as_ptr(),
        version: 1,
        methods: 2,
        requests: CONSTRAINT_REQUESTS.as_ptr(),
        events: 0,
        signals: ptr::null(),
    };
    static REL_EVENT: Message = message(c"relative_motion", c"uuffff", ptr::null());
    static REL: Interface = Interface {
        name: c"zwp_relative_pointer_v1".as_ptr(),
        version: 1,
        methods: 1,
        requests: &DESTROY,
        events: 1,
        signals: &REL_EVENT,
    };
    static REL_TYPES: Types = Types([
        &REL,
        &raw const wl_pointer_interface,
        ptr::null(),
        ptr::null(),
        ptr::null(),
    ]);
    static REL_REQUESTS: [Message; 2] = [
        message(c"destroy", c"", ptr::null()),
        message(c"get_relative_pointer", c"no", REL_TYPES.0.as_ptr()),
    ];
    static REL_MANAGER: Interface = Interface {
        name: c"zwp_relative_pointer_manager_v1".as_ptr(),
        version: 1,
        methods: 2,
        requests: REL_REQUESTS.as_ptr(),
        events: 0,
        signals: ptr::null(),
    };
    #[derive(Default)]
    struct Events {
        constraints: Cell<*mut c_void>,
        manager: Cell<*mut c_void>,
        active: Cell<bool>,
        dx: Cell<f64>,
        dy: Cell<f64>,
    }
    unsafe extern "C" fn global(
        data: *mut c_void,
        registry: *mut c_void,
        id: u32,
        name: *const c_char,
        _: u32,
    ) {
        unsafe {
            let e = &*data.cast::<Events>();
            let name = CStr::from_ptr(name);
            let (interface, target) = if name == c"zwp_pointer_constraints_v1" {
                (&CONSTRAINTS, &e.constraints)
            } else if name == c"zwp_relative_pointer_manager_v1" {
                (&REL_MANAGER, &e.manager)
            } else {
                return;
            };
            target.set(wl_proxy_marshal_flags(
                registry,
                0,
                interface,
                1,
                0,
                id,
                interface.name,
                1u32,
                ptr::null::<c_void>(),
            ));
        }
    }
    unsafe extern "C" fn removed(_: *mut c_void, _: *mut c_void, _: u32) {}
    unsafe extern "C" fn locked(data: *mut c_void, _: *mut c_void) {
        unsafe {
            (*data.cast::<Events>()).active.set(true);
        }
    }
    unsafe extern "C" fn unlocked(data: *mut c_void, _: *mut c_void) {
        unsafe {
            (*data.cast::<Events>()).active.set(false);
        }
    }
    unsafe extern "C" fn motion(
        data: *mut c_void,
        _: *mut c_void,
        _: u32,
        _: u32,
        _: i32,
        _: i32,
        dx: i32,
        dy: i32,
    ) {
        unsafe {
            let e = &*data.cast::<Events>();
            if e.active.get() {
                e.dx.set(e.dx.get() + f64::from(dx) / 256.0);
                e.dy.set(e.dy.get() + f64::from(dy) / 256.0);
            }
        }
    }
    // get_pointer inherits Qt's seat version. Consume all ordinary pointer
    // events through the public dispatcher, including newer frame/axis events.
    // Qt owns ordinary input; only the separate relative-motion object is read.
    unsafe extern "C" fn pointer_event(
        _: *const c_void,
        _: *mut c_void,
        _: u32,
        _: *const c_void,
        _: *mut c_void,
    ) -> i32 {
        0
    }
    static REGISTRY_LISTENERS: Listeners<2> =
        Listeners([global as *const c_void, removed as *const c_void]);
    static LOCK_LISTENERS: Listeners<2> =
        Listeners([locked as *const c_void, unlocked as *const c_void]);
    static REL_LISTENERS: Listeners<1> = Listeners([motion as *const c_void]);
    #[derive(Default)]
    struct Capture {
        display: *mut c_void,
        queue: *mut c_void,
        pointer: *mut c_void,
        relative: *mut c_void,
        lock: *mut c_void,
        surface: *mut c_void,
        events: Box<Events>,
    }
    thread_local! {static STATE:RefCell<Capture>=RefCell::new(Capture::default());}
    impl Capture {
        unsafe fn release(&mut self) {
            unsafe {
                if !self.lock.is_null() {
                    wl_proxy_marshal_flags(self.lock, 0, ptr::null(), 1, 1);
                    self.lock = ptr::null_mut();
                }
                if !self.relative.is_null() {
                    wl_proxy_marshal_flags(self.relative, 0, ptr::null(), 1, 1);
                    self.relative = ptr::null_mut();
                }
                if !self.display.is_null() {
                    wl_display_flush(self.display);
                }
                self.surface = ptr::null_mut();
                self.events.active.set(false);
                self.events.dx.set(0.0);
                self.events.dy.set(0.0);
            }
        }
        unsafe fn update(&mut self, enabled: bool) -> J {
            unsafe {
                let binding = if enabled {
                    crate::shortcuts::pointer_binding()
                } else {
                    None
                };
                if let Some((display, seat, surface)) = binding {
                    if self.display.is_null() {
                        self.display = display;
                        self.queue = wl_display_create_queue(display);
                        let registry = wl_proxy_marshal_flags(
                            display,
                            1,
                            &wl_registry_interface,
                            1,
                            0,
                            ptr::null::<c_void>(),
                        );
                        wl_proxy_set_queue(registry, self.queue);
                        wl_proxy_add_listener(
                            registry,
                            REGISTRY_LISTENERS.0.as_ptr(),
                            (&*self.events as *const Events).cast_mut().cast(),
                        );
                        wl_display_roundtrip_queue(display, self.queue);
                        wl_proxy_destroy(registry);
                        self.pointer = wl_proxy_marshal_flags(
                            seat,
                            0,
                            &wl_pointer_interface,
                            wl_proxy_get_version(seat),
                            0,
                            ptr::null::<c_void>(),
                        );
                        wl_proxy_set_queue(self.pointer, self.queue);
                        wl_proxy_add_dispatcher(
                            self.pointer,
                            pointer_event,
                            ptr::null(),
                            ptr::null_mut(),
                        );
                    }
                    if self.surface != surface {
                        self.release();
                        if !self.events.constraints.get().is_null()
                            && !self.events.manager.get().is_null()
                        {
                            self.surface = surface;
                            self.relative = wl_proxy_marshal_flags(
                                self.events.manager.get(),
                                1,
                                &REL,
                                1,
                                0,
                                ptr::null::<c_void>(),
                                self.pointer,
                            );
                            wl_proxy_add_listener(
                                self.relative,
                                REL_LISTENERS.0.as_ptr(),
                                (&*self.events as *const Events).cast_mut().cast(),
                            );
                            self.lock = wl_proxy_marshal_flags(
                                self.events.constraints.get(),
                                1,
                                &LOCK,
                                1,
                                0,
                                ptr::null::<c_void>(),
                                surface,
                                self.pointer,
                                ptr::null::<c_void>(),
                                2u32,
                            );
                            wl_proxy_add_listener(
                                self.lock,
                                LOCK_LISTENERS.0.as_ptr(),
                                (&*self.events as *const Events).cast_mut().cast(),
                            );
                            wl_display_flush(display);
                        }
                    }
                    wl_display_dispatch_queue_pending(display, self.queue);
                } else {
                    self.release();
                }
                let dx = self.events.dx.get().trunc().clamp(-32767.0, 32767.0);
                let dy = self.events.dy.get().trunc().clamp(-32767.0, 32767.0);
                self.events.dx.set(self.events.dx.get() - dx);
                self.events.dy.set(self.events.dy.get() - dy);
                J::obj([
                    ("active", self.events.active.get().into()),
                    (
                        "available",
                        (!self.events.manager.get().is_null()
                            && !self.events.constraints.get().is_null())
                        .into(),
                    ),
                    ("x", dx.into()),
                    ("y", dy.into()),
                ])
            }
        }
    }
    pub fn call(enabled: bool) -> J {
        STATE.with(|s| unsafe { s.borrow_mut().update(enabled) })
    }
    pub fn active() -> bool {
        STATE.with(|s| s.borrow().events.active.get())
    }
}
pub fn active() -> bool {
    #[cfg(target_os = "linux")]
    {
        native::active()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}
pub fn call(enabled: bool) -> J {
    #[cfg(target_os = "linux")]
    {
        native::call(enabled)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = enabled;
        J::obj([("active", false.into()), ("available", false.into())])
    }
}
