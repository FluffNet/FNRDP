//! Bounded MS-RDPEFS transport. FreeRDP owns the secured static channel;
//! Rust owns operation IDs and the full 64-bit wire fields.
use super::*;
use std::sync::mpsc::{self, Receiver, SyncSender};
unsafe extern "C" {
    fn WTSVirtualChannelOpen(server: *mut c_void, session: u32, name: *const c_char)
    -> *mut c_void;
    fn WTSVirtualChannelClose(channel: *mut c_void) -> i32;
    fn WTSVirtualChannelRead(
        channel: *mut c_void,
        timeout: u32,
        bytes: *mut u8,
        size: u32,
        read: *mut u32,
    ) -> i32;
    fn WTSVirtualChannelWrite(
        channel: *mut c_void,
        bytes: *const u8,
        size: u32,
        written: *mut u32,
    ) -> i32;
}
pub fn u16at(b: &[u8], i: usize) -> Result<u16, i32> {
    Ok(u16::from_le_bytes(
        b.get(i..i + 2).ok_or(5)?.try_into().unwrap(),
    ))
}
pub fn u32at(b: &[u8], i: usize) -> Result<u32, i32> {
    Ok(u32::from_le_bytes(
        b.get(i..i + 4).ok_or(5)?.try_into().unwrap(),
    ))
}
pub fn u64at(b: &[u8], i: usize) -> Result<u64, i32> {
    Ok(u64::from_le_bytes(
        b.get(i..i + 8).ok_or(5)?.try_into().unwrap(),
    ))
}
pub fn w16(b: &mut Vec<u8>, v: u16) {
    b.extend(v.to_le_bytes());
}
pub fn w32(b: &mut Vec<u8>, v: u32) {
    b.extend(v.to_le_bytes());
}
pub fn w64(b: &mut Vec<u8>, v: u64) {
    b.extend(v.to_le_bytes());
}
pub fn text(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect()
}
pub fn string(b: &[u8]) -> Result<String, i32> {
    if b.len() % 2 != 0 {
        return Err(5);
    }
    String::from_utf16(
        &b.chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|c| *c != 0)
            .collect::<Vec<_>>(),
    )
    .map_err(|_| 84)
}
fn packet(kind: u16) -> Vec<u8> {
    let mut b = vec![];
    w16(&mut b, 0x4472);
    w16(&mut b, kind);
    b
}
struct Request {
    device: u32,
    file: u32,
    major: u32,
    minor: u32,
    body: Vec<u8>,
    reply: SyncSender<Result<Vec<u8>, i32>>,
}
#[derive(Clone)]
pub struct Client {
    queue: SyncSender<Request>,
    stop: Arc<AtomicBool>,
}
impl Client {
    pub fn posix(&self, device: u32, request: &J) -> Result<J, i32> {
        let mut input = crate::rdp::drive::MAGIC.to_vec();
        input.extend(request.encode().as_bytes());
        let mut b = vec![];
        w32(&mut b, 256 * 1024);
        w32(&mut b, input.len() as u32);
        w32(&mut b, crate::rdp::drive::CONTROL);
        b.resize(32, 0);
        b.extend(input);
        let file = u32::try_from(request["file"].int()).map_err(|_| 9)?;
        let response = self.call(device, file, 14, 0, b).map_err(|_| 95)?;
        let n = u32at(&response, 0)? as usize;
        let reply = J::parse(response.get(4..4 + n).ok_or(5)?).map_err(|_| 95)?;
        if reply["error"].int() != 0 {
            Err(reply["error"].int() as i32)
        } else {
            Ok(reply["value"].clone())
        }
    }
    pub fn xps(&self, device: u32) -> Result<(), i32> {
        let mut b = vec![];
        w16(&mut b, 0x5052);
        w16(&mut b, 0x5543);
        w32(&mut b, device);
        w32(&mut b, 0);
        self.call(device, 0, u32::MAX, 0, b).map(|_| ())
    }
    pub fn call(
        &self,
        device: u32,
        file: u32,
        major: u32,
        minor: u32,
        body: Vec<u8>,
    ) -> Result<Vec<u8>, i32> {
        if self.stop.load(Ordering::Acquire) || body.len() > PACKET {
            return Err(107);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        self.queue
            .try_send(Request {
                device,
                file,
                major,
                minor,
                body,
                reply: tx,
            })
            .map_err(|_| 11)?;
        rx.recv_timeout(Duration::from_secs(30)).map_err(|_| 110)?
    }
    pub fn open(
        &self,
        device: u32,
        path: &str,
        access: u32,
        disposition: u32,
        options: u32,
    ) -> Result<u32, i32> {
        let mut b = vec![];
        w32(&mut b, access);
        w64(&mut b, 0);
        w32(&mut b, 0);
        w32(&mut b, 7);
        w32(&mut b, disposition);
        w32(&mut b, options);
        let name = text(&path.replace('/', "\\"));
        w32(&mut b, name.len() as u32);
        b.extend(name);
        u32at(&self.call(device, 0, 0, 0, b)?, 0)
    }
    pub fn close(&self, device: u32, file: u32) -> Result<(), i32> {
        self.call(device, file, 2, 0, vec![0; 32]).map(|_| ())
    }
    pub fn read(&self, device: u32, file: u32, offset: u64, length: u32) -> Result<Vec<u8>, i32> {
        let mut b = vec![];
        w32(&mut b, length);
        w64(&mut b, offset);
        b.resize(32, 0);
        let data = match self.call(device, file, 3, 0, b) {
            Ok(b) => b,
            Err(61) => return Ok(vec![]),
            Err(e) => return Err(e),
        };
        let n = u32at(&data, 0)? as usize;
        if n > length as usize {
            return Err(5);
        }
        Ok(data.get(4..4 + n).ok_or(5)?.to_vec())
    }
    pub fn write(&self, device: u32, file: u32, offset: u64, data: &[u8]) -> Result<u32, i32> {
        let mut b = vec![];
        w32(&mut b, data.len() as u32);
        w64(&mut b, offset);
        b.resize(32, 0);
        b.extend(data);
        let n = u32at(&self.call(device, file, 4, 0, b)?, 0)?;
        if n as usize > data.len() {
            return Err(5);
        }
        Ok(n)
    }
    pub fn info(&self, device: u32, file: u32, class: u32) -> Result<Vec<u8>, i32> {
        let mut b = vec![];
        w32(&mut b, class);
        b.resize(32, 0);
        let data = self.call(device, file, 5, 0, b)?;
        let n = u32at(&data, 0)? as usize;
        Ok(data.get(4..4 + n).ok_or(5)?.to_vec())
    }
    pub fn set(&self, device: u32, file: u32, class: u32, data: &[u8]) -> Result<(), i32> {
        let mut b = vec![];
        w32(&mut b, class);
        w32(&mut b, data.len() as u32);
        b.resize(32, 0);
        b.extend(data);
        self.call(device, file, 6, 0, b).map(|_| ())
    }
    pub fn list(&self, device: u32, path: &str) -> Result<J, i32> {
        let file = self.open(device, path, 0x00100081, 1, 1)?;
        let result = (|| {
            let mut rows = Vec::new();
            let mut first = true;
            loop {
                let name = if first {
                    text(&format!(
                        "{}\\*",
                        path.replace('/', "\\").trim_end_matches('\\')
                    ))
                } else {
                    vec![]
                };
                let mut b = vec![];
                w32(&mut b, 1);
                b.push(u8::from(first));
                w32(&mut b, name.len() as u32);
                b.resize(32, 0);
                b.extend(name);
                first = false;
                let data = match self.call(device, file, 12, 1, b) {
                    Ok(d) => d,
                    Err(61) => break,
                    Err(e) => return Err(e),
                };
                let n = u32at(&data, 0)? as usize;
                if n == 0 {
                    break;
                }
                let data = data.get(4..4 + n).ok_or(5)?;
                let mut at = 0;
                loop {
                    let name_len = u32at(data, at + 60)? as usize;
                    let name = string(data.get(at + 64..at + 64 + name_len).ok_or(5)?)?;
                    if valid_component(&name) {
                        rows.push(entry(
                            &name,
                            u64at(data, at + 40)? as i64,
                            u32at(data, at + 56)? & 16 != 0,
                            unix_time(u64at(data, at + 24)?),
                        ));
                    }
                    if rows.len() > 100000 {
                        return Err(75);
                    }
                    let next = u32at(data, at)? as usize;
                    if next == 0 {
                        break;
                    }
                    if next < 64 {
                        return Err(5);
                    }
                    at = at.checked_add(next).ok_or(5)?;
                }
            }
            Ok(J::Array(rows))
        })();
        let closed = self.close(device, file);
        result.and_then(|r| closed.map(|()| r))
    }
}
pub fn unix_time(t: u64) -> i64 {
    (t / 10000000) as i64 - 11644473600
}
fn send(channel: usize, b: &[u8]) -> Result<(), i32> {
    let mut n = 0;
    if unsafe { WTSVirtualChannelWrite(channel as _, b.as_ptr(), b.len() as u32, &mut n) } != 0
        && n as usize == b.len()
    {
        Ok(())
    } else {
        Err(107)
    }
}
fn capabilities() -> Vec<u8> {
    let mut b = packet(0x5350);
    w16(&mut b, 3);
    w16(&mut b, 0);
    w16(&mut b, 1);
    w16(&mut b, 44);
    w32(&mut b, 2);
    w32(&mut b, 0);
    w32(&mut b, 0);
    w16(&mut b, 1);
    w16(&mut b, 12);
    for v in [0xffffu32, 0, 7, 1, 0, 0] {
        w32(&mut b, v)
    }
    for (kind, version) in [(2, 1), (4, 2)] {
        w16(&mut b, kind);
        w16(&mut b, 8);
        w32(&mut b, version)
    }
    b
}
type Pending = BTreeMap<u32, (u32, Instant, SyncSender<Result<Vec<u8>, i32>>)>;
fn handle(
    channel: usize,
    b: &[u8],
    state: &Arc<State>,
    pending: &mut Pending,
    client_id: &mut u32,
) -> Result<(), i32> {
    if u16at(b, 0)? != 0x4472 {
        return Ok(());
    }
    match u16at(b, 2)? {
        0x4343 => {
            *client_id = u32at(b, 8)?;
        }
        0x434e => {
            send(channel, &capabilities())?;
            let mut r = packet(0x4343);
            w16(&mut r, 1);
            w16(&mut r, 12);
            w32(&mut r, *client_id);
            send(channel, &r)?;
        }
        0x4350 => send(channel, &packet(0x554c))?,
        0x4441 => {
            let count = u32at(b, 4)? as usize;
            if count > 128 {
                return Err(5);
            }
            let mut at = 8;
            for _ in 0..count {
                let kind = u32at(b, at)?;
                let id = u32at(b, at + 4)?;
                let n = u32at(b, at + 16)? as usize;
                let dos = b.get(at + 8..at + 16).ok_or(5)?;
                let data = b.get(at + 20..at + 20 + n).ok_or(5)?;
                let status = if kind == 8 {
                    let label = crate::shared_folder::announced(dos, data);
                    let mut drives = state.drives.lock().unwrap();
                    let label = if label.is_empty() || drives.contains_key(&label) {
                        format!("Drive-{id}")
                    } else {
                        label
                    };
                    if drives.len() < 32 {
                        drives.insert(label.clone(), id);
                        eprintln!("Client folder ready: {label}");
                        0
                    } else {
                        0xc000009a
                    }
                } else if kind == 4 {
                    match super::printing::Printer::announce(id, data) {
                        Ok(p) => {
                            let mut printers = state.printers.lock().unwrap();
                            if printers.len() >= 32 || printers.iter().any(|v| v.id == id) {
                                0xc000009a
                            } else {
                                printers.push(p);
                                0
                            }
                        }
                        Err(_) => 0xc000000d,
                    }
                } else {
                    0xc00000bb
                };
                let mut r = packet(0x6472);
                w32(&mut r, id);
                w32(&mut r, status);
                send(channel, &r)?;
                at += 20 + n;
            }
        }
        0x444d => {
            let count = u32at(b, 4)?;
            if count > 128 {
                return Err(5);
            }
            for i in 0..count {
                let id = u32at(b, 8 + i as usize * 4)?;
                state.drives.lock().unwrap().retain(|_, v| *v != id);
                state.printers.lock().unwrap().retain(|p| p.id != id);
            }
        }
        0x4943 => {
            let device = u32at(b, 4)?;
            let id = u32at(b, 8)?;
            let status = u32at(b, 12)?;
            if let Some((expected, _, reply)) = pending.remove(&id) {
                let result = if device != expected {
                    Err(5)
                } else if status != 0 {
                    Err(error(status))
                } else {
                    Ok(b.get(16..).ok_or(5)?.to_vec())
                };
                let _ = reply.try_send(result);
            }
        }
        _ => {}
    }
    Ok(())
}
pub fn start(
    vcm: *mut c_void,
    state: Arc<State>,
) -> Result<(Client, thread::JoinHandle<()>), String> {
    let channel = unsafe { WTSVirtualChannelOpen(vcm, u32::MAX, c"rdpdr".as_ptr()) } as usize;
    if channel == 0 {
        return Err("Client did not enable device redirection".into());
    }
    let (tx, rx) = mpsc::sync_channel(32);
    let client = Client {
        queue: tx,
        stop: state.stop.clone(),
    };
    let worker = thread::spawn(move || {
        let result = run(channel, rx, &state);
        if let Err(e) = result {
            eprintln!("Device channel ended: {e}")
        };
        state.stop.store(true, Ordering::Release);
        unsafe { WTSVirtualChannelClose(channel as _) };
    });
    Ok((client, worker))
}
fn run(channel: usize, rx: Receiver<Request>, state: &Arc<State>) -> Result<(), i32> {
    let mut b = packet(0x496e);
    w16(&mut b, 1);
    w16(&mut b, 12);
    w32(&mut b, std::process::id());
    send(channel, &b)?;
    let mut client_id = std::process::id();
    let mut next = 0u32;
    let mut pending = BTreeMap::new();
    while !state.stop.load(Ordering::Acquire) {
        while let Ok(r) = rx.try_recv() {
            if r.major == u32::MAX {
                let result = send(channel, &r.body).map(|()| vec![]);
                let _ = r.reply.try_send(result);
                continue;
            }
            if pending.len() >= 128 {
                let _ = r.reply.try_send(Err(11));
                continue;
            }
            next = next.checked_add(1).ok_or(75)?;
            let mut b = packet(0x4952);
            for v in [r.device, r.file, next, r.major, r.minor] {
                w32(&mut b, v)
            }
            b.extend(r.body);
            pending.insert(next, (r.device, Instant::now(), r.reply));
            send(channel, &b)?;
        }
        let mut n = 0;
        while unsafe { WTSVirtualChannelRead(channel as _, 0, ptr::null_mut(), 0, &mut n) } != 0
            && n > 0
        {
            if n as usize > PACKET {
                return Err(75);
            }
            let mut b = vec![0; n as usize];
            if unsafe { WTSVirtualChannelRead(channel as _, 0, b.as_mut_ptr(), n, &mut n) } == 0 {
                return Err(107);
            }
            b.truncate(n as usize);
            handle(channel, &b, state, &mut pending, &mut client_id)?;
        }
        pending.retain(|_, (_, at, reply)| {
            if at.elapsed() > Duration::from_secs(25) {
                let _ = reply.try_send(Err(110));
                false
            } else {
                true
            }
        });
        thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sixty_four_bit_offsets_and_unicode_are_lossless() {
        let mut b = vec![];
        w64(&mut b, (1u64 << 32) + 123);
        assert_eq!(u64at(&b, 0), Ok(4294967419));
        assert_eq!(string(&text("שלום😀")), Ok("שלום😀".into()));
        assert!(u64at(&b, 1).is_err());
    }
}
