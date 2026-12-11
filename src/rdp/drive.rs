//! Extend the system drive plugin through FreeRDP's public device-service ABI.
//! Standard requests remain in FreeRDP. Rust adds durable flush and negotiated
//! POSIX operations; no private library layouts or C/C++ runtime shim is used.
use super::abi::*;
use crate::json::J;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    ffi::{CStr, c_char, c_void},
    fs::{self, File},
    path::PathBuf,
    ptr,
    sync::{Arc, Mutex, OnceLock},
};
pub(crate) mod posix;
pub const CONTROL: u32 = 0x0009_3e00;
pub const MAGIC: &[u8] = b"FNRDP-POSIX-1\0";
type Provider =
    unsafe extern "C" fn(*const c_char, *const c_char, *const c_char, u32) -> *mut c_void;
unsafe extern "C" {
    fn freerdp_get_current_addin_provider() -> Option<Provider>;
    fn freerdp_register_addin_provider(provider: Option<Provider>, flags: u32) -> i32;
    fn freerdp_channels_load_static_addin_entry(
        name: *const c_char,
        sub: *const c_char,
        kind: *const c_char,
        flags: u32,
    ) -> *mut c_void;
    fn Stream_New(buffer: *mut u8, size: usize) -> *mut HostStream;
    fn Stream_Free(stream: *mut HostStream, buffer: i32);
    fn Stream_GetRemainingLength(stream: *const HostStream) -> usize;
    fn Stream_EnsureRemainingCapacity(stream: *mut HostStream, size: usize) -> i32;
}
static PREVIOUS: OnceLock<Option<Provider>> = OnceLock::new();
static ENTRY: OnceLock<usize> = OnceLock::new();
pub unsafe fn install() {
    unsafe {
        let previous = freerdp_get_current_addin_provider();
        if previous.is_some_and(|p| p as usize == provider as *const () as usize) {
            return;
        }
        PREVIOUS.get_or_init(|| previous);
        freerdp_register_addin_provider(Some(provider), 0);
    }
}
unsafe extern "C" fn provider(
    name: *const c_char,
    sub: *const c_char,
    kind: *const c_char,
    flags: u32,
) -> *mut c_void {
    unsafe {
        if !name.is_null() && CStr::from_ptr(name).to_bytes() == b"fnrdpgfx" {
            return crate::native_graphics::client::entry as *mut c_void;
        }
        let original = PREVIOUS.get().copied().flatten().map_or_else(
            || freerdp_channels_load_static_addin_entry(name, sub, kind, flags),
            |p| p(name, sub, kind, flags),
        );
        if !name.is_null() && CStr::from_ptr(name).to_bytes() == b"rdpsnd" {
            return super::audio::provider(sub, original);
        }
        if !name.is_null()
            && CStr::from_ptr(name).to_bytes() == b"drive"
            && !kind.is_null()
            && CStr::from_ptr(kind).to_bytes() == b"DeviceServiceEntry"
            && !original.is_null()
        {
            ENTRY.get_or_init(|| original as usize);
            entry as *mut c_void
        } else {
            original
        }
    }
}
type Register = unsafe extern "C" fn(*mut c_void, *mut DriveDevice) -> u32;
thread_local! {static REGISTRATION:RefCell<Option<(Register,PathBuf)>>=const {RefCell::new(None)};}
struct Device {
    root: PathBuf,
    request: unsafe extern "C" fn(*mut DriveDevice, *mut DriveIrp) -> u32,
    free: unsafe extern "C" fn(*mut DriveDevice) -> u32,
    files: Mutex<BTreeMap<u32, File>>,
    locks: Mutex<BTreeMap<(u32, String), File>>,
}
fn devices() -> &'static Mutex<BTreeMap<usize, Arc<Device>>> {
    static V: OnceLock<Mutex<BTreeMap<usize, Arc<Device>>>> = OnceLock::new();
    V.get_or_init(|| Mutex::new(BTreeMap::new()))
}
struct Pending {
    complete: unsafe extern "C" fn(*mut DriveIrp) -> u32,
    discard: unsafe extern "C" fn(*mut DriveIrp) -> u32,
    start: usize,
    create: Option<PathBuf>,
    control: Option<J>,
}
fn pending() -> &'static Mutex<BTreeMap<usize, Pending>> {
    static V: OnceLock<Mutex<BTreeMap<usize, Pending>>> = OnceLock::new();
    V.get_or_init(|| Mutex::new(BTreeMap::new()))
}
unsafe extern "C" fn entry(ep: *mut DriveEntry) -> u32 {
    unsafe {
        if ep.is_null() || (*ep).device.is_null() {
            return 13;
        }
        let original: unsafe extern "C" fn(*mut DriveEntry) -> u32 =
            std::mem::transmute(*ENTRY.get().unwrap());
        let path = (*(*ep).device).Path;
        let Some(register) = (*ep).RegisterDevice else {
            return 13;
        };
        if path.is_null() {
            return original(ep);
        }
        let root = PathBuf::from(CStr::from_ptr(path).to_string_lossy().into_owned());
        let Ok(root) = fs::canonicalize(root) else {
            return original(ep);
        };
        REGISTRATION.with(|v| *v.borrow_mut() = Some((register, root)));
        (*ep).RegisterDevice = Some(register_device);
        let result = original(ep);
        (*ep).RegisterDevice = Some(register);
        REGISTRATION.with(|v| v.borrow_mut().take());
        result
    }
}
unsafe extern "C" fn register_device(manager: *mut c_void, device: *mut DriveDevice) -> u32 {
    unsafe {
        let Some((register, root)) = REGISTRATION.with(|v| v.borrow().clone()) else {
            return 13;
        };
        if device.is_null() {
            return 13;
        }
        let (Some(request), Some(free)) = ((*device).IRPRequest, (*device).Free) else {
            return register(manager, device);
        };
        // FreeRDP sanitizes the short DOS alias. Preserve a friendly full name
        // in the public DeviceData stream; Windows uses this instead of alias.
        let label = crate::shared_folder::label(&root);
        let bytes = label.as_bytes();
        let data = Stream_New(ptr::null_mut(), bytes.len() + 1);
        if data.is_null() {
            return 8;
        }
        ptr::copy_nonoverlapping(bytes.as_ptr(), (*data).buffer, bytes.len());
        *(*data).buffer.add(bytes.len()) = 0;
        (*data).pointer = (*data).buffer.add(bytes.len() + 1);
        (*data).length = bytes.len() + 1;
        let old = (*device).data;
        (*device).name = c"FNRDP".as_ptr().cast_mut();
        (*device).data = data;
        if !old.is_null() {
            Stream_Free(old, 1);
        }
        let result = register(manager, device);
        if result == 0 {
            devices().lock().unwrap().insert(
                device as usize,
                Arc::new(Device {
                    root,
                    request,
                    free,
                    files: Mutex::new(BTreeMap::new()),
                    locks: Mutex::new(BTreeMap::new()),
                }),
            );
            (*device).IRPRequest = Some(request_irp);
            (*device).Free = Some(free_device);
            eprintln!("Rust drive extensions ready");
        }
        result
    }
}
unsafe fn input(irp: *mut DriveIrp) -> Vec<u8> {
    unsafe {
        let s = (*irp).input;
        if s.is_null() {
            return vec![];
        }
        let n = Stream_GetRemainingLength(s).min(1024 * 1024 + 64);
        std::slice::from_raw_parts((*s).pointer, n).to_vec()
    }
}
unsafe extern "C" fn request_irp(device: *mut DriveDevice, irp: *mut DriveIrp) -> u32 {
    unsafe {
        let Some(state) = devices().lock().unwrap().get(&(device as usize)).cloned() else {
            return 13;
        };
        if irp.is_null() {
            return 13;
        }
        let (Some(complete), Some(discard)) = ((*irp).Complete, (*irp).Discard) else {
            return 13;
        };
        let b = input(irp);
        let mut create = None;
        let mut control = None;
        if (*irp).MajorFunction == 0 && b.len() >= 32 {
            let n = u32::from_le_bytes(b[28..32].try_into().unwrap()) as usize;
            if let Some(raw) = b.get(32..32 + n).filter(|_| n % 2 == 0) {
                let units = raw
                    .chunks_exact(2)
                    .map(|v| u16::from_le_bytes([v[0], v[1]]))
                    .take_while(|v| *v != 0)
                    .collect::<Vec<_>>();
                if let Ok(path) = String::from_utf16(&units) {
                    create = posix::path(&state.root, &path.replace('\\', "/"), true).ok();
                }
            }
        }
        if (*irp).MajorFunction == 0 && create.is_none() {
            (*irp).IoStatus = 0xc0000022;
            let s = (*irp).output;
            if !s.is_null() {
                let start = (*s).pointer.offset_from((*s).buffer) as usize;
                write(irp, start, &[0; 5]);
            }
            return complete(irp);
        }
        if (*irp).MajorFunction == 14
            && b.len() >= 32
            && u32::from_le_bytes(b[8..12].try_into().unwrap()) == CONTROL
        {
            let n = u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize;
            if let Some(raw) = b.get(32..32 + n).and_then(|v| v.strip_prefix(MAGIC)) {
                control = J::parse(raw).ok();
            }
        }
        let s = (*irp).output;
        if !s.is_null() && pending().lock().unwrap().len() < 4096 {
            let start = (*s).pointer.offset_from((*s).buffer) as usize;
            pending().lock().unwrap().insert(
                irp as usize,
                Pending {
                    complete,
                    discard,
                    start,
                    create,
                    control,
                },
            );
            (*irp).Complete = Some(complete_irp);
            (*irp).Discard = Some(discard_irp);
        }
        (state.request)(device, irp)
    }
}
unsafe fn write(irp: *mut DriveIrp, start: usize, bytes: &[u8]) -> bool {
    unsafe {
        let s = (*irp).output;
        if s.is_null() || start > (*s).length {
            return false;
        }
        (*s).pointer = (*s).buffer.add(start);
        if Stream_EnsureRemainingCapacity(s, bytes.len()) == 0 {
            return false;
        }
        ptr::copy_nonoverlapping(bytes.as_ptr(), (*s).pointer, bytes.len());
        (*s).pointer = (*s).pointer.add(bytes.len());
        true
    }
}
unsafe extern "C" fn complete_irp(irp: *mut DriveIrp) -> u32 {
    unsafe {
        let Some(p) = pending().lock().unwrap().remove(&(irp as usize)) else {
            return 13;
        };
        if let Some(state) = devices()
            .lock()
            .unwrap()
            .get(&((*irp).device as usize))
            .cloned()
        {
            if (*irp).MajorFunction == 0 && (*irp).IoStatus == 0 {
                let s = (*irp).output;
                if !s.is_null() && (*s).pointer.offset_from((*s).buffer) as usize >= p.start + 4 {
                    let id = u32::from_le_bytes(
                        std::slice::from_raw_parts((*s).buffer.add(p.start), 4)
                            .try_into()
                            .unwrap(),
                    );
                    if let Some(path) = p.create {
                        if let Ok(file) = fs::OpenOptions::new()
                            .read(true)
                            .write(true)
                            .open(&path)
                            .or_else(|_| File::open(path))
                        {
                            state.files.lock().unwrap().insert(id, file);
                        }
                    }
                }
            } else if (*irp).MajorFunction == 2 {
                state.files.lock().unwrap().remove(&(*irp).FileId);
                state
                    .locks
                    .lock()
                    .unwrap()
                    .retain(|(file, _), _| *file != (*irp).FileId);
            } else if (*irp).MajorFunction == 9 {
                // WinPR opens drive FILE streams unbuffered. The original
                // plugin queues this IRP behind preceding writes, so syncing
                // the same pinned inode is a real durability barrier.
                let files = state.files.lock().unwrap();
                (*irp).IoStatus = match files.get(&(*irp).FileId).map(File::sync_all) {
                    Some(Ok(())) => 0,
                    Some(Err(_)) => 0xc0000185,
                    None => 0xc0000008,
                };
                write(irp, p.start, &[0; 4]);
            }
            if let Some(request) = p.control {
                let result = if matches!(request["op"].str(), "lock" | "unlock-owner") {
                    native_lock(&state, (*irp).FileId, &request)
                } else {
                    posix::execute(&state.root, &request)
                };
                let reply = match result {
                    Ok(value) => J::obj([("value", value)]),
                    Err(e) => J::obj([("error", (e as i64).into())]),
                }
                .encode()
                .into_bytes();
                let mut payload = (reply.len() as u32).to_le_bytes().to_vec();
                payload.extend(reply);
                (*irp).IoStatus = if write(irp, p.start, &payload) {
                    0
                } else {
                    0xc000009a
                };
            }
        }
        (*irp).Complete = Some(p.complete);
        (*irp).Discard = Some(p.discard);
        (p.complete)(irp)
    }
}
fn native_lock(state: &Device, id: u32, r: &J) -> Result<J, i32> {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    }
    let owner = r["owner"].str();
    if owner.len() > 32 {
        return Err(22);
    }
    let key = (id, owner.to_owned());
    let mut locks = state.locks.lock().unwrap();
    if r["op"].str() == "unlock-owner" {
        locks.remove(&key);
        return Ok(J::Null);
    }
    if !locks.contains_key(&key) {
        if locks.len() >= 1024 {
            return Err(24);
        }
        let files = state.files.lock().unwrap();
        let file = files.get(&id).ok_or(9)?;
        let proc = PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
        let handle = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&proc)
            .or_else(|_| File::open(proc))
            .map_err(|e| e.raw_os_error().unwrap_or(5))?;
        locks.insert(key.clone(), handle);
    }
    let mut lock: HostFlock = unsafe { std::mem::zeroed() };
    lock.l_type = r["type"].int() as i16;
    lock.l_whence = r["whence"].int() as i16;
    lock.l_start = r["start"].str().parse().map_err(|_| 22)?;
    lock.l_len = r["length"].str().parse().map_err(|_| 22)?;
    if ![0, 1, 2].contains(&lock.l_type) || lock.l_whence != 0 || lock.l_start < 0 || lock.l_len < 0
    {
        return Err(22);
    }
    let cmd = if r["query"].bool() { 36 } else { 37 };
    if unsafe { fcntl(locks[&key].as_raw_fd(), cmd, &mut lock) } < 0 {
        return Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(5));
    }
    Ok(J::obj([
        ("type", (lock.l_type as i64).into()),
        ("start", lock.l_start.to_string().into()),
        ("length", lock.l_len.to_string().into()),
        ("pid", (lock.l_pid as i64).into()),
    ]))
}
unsafe extern "C" fn discard_irp(irp: *mut DriveIrp) -> u32 {
    unsafe {
        let Some(p) = pending().lock().unwrap().remove(&(irp as usize)) else {
            return 13;
        };
        (*irp).Complete = Some(p.complete);
        (*irp).Discard = Some(p.discard);
        (p.discard)(irp)
    }
}
unsafe extern "C" fn free_device(device: *mut DriveDevice) -> u32 {
    unsafe {
        let Some(state) = devices().lock().unwrap().get(&(device as usize)).cloned() else {
            return 13;
        };
        let result = (state.free)(device);
        devices().lock().unwrap().remove(&(device as usize));
        result
    }
}
