//! Enhanced encrypted RDP multitransport, using public FreeRDP I/O and channel
//! callbacks. Authentication and control remain on TCP. The host migrates
//! RDPGFX; clients also follow a peer's other reliable DVC migrations.
pub mod broker;
mod probe;
mod reliable;
mod tls;
mod tunnel;
mod bulk;
mod socket;
use crate::rdp::abi::*;
use std::{
    collections::{HashMap, HashSet},
    ffi::{CStr, c_void},
    net::ToSocketAddrs,
    path::PathBuf,
    ptr,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
type Send = unsafe extern "C" fn(*mut c_void, u16, *const u8, usize) -> i32;
type Receive = unsafe extern "C" fn(*mut c_void, u16, *const u8, usize, u32, usize) -> i32;
unsafe extern "C" {
    fn freerdp_get_io_callbacks(context: *mut Context) -> *const TransportIo;
    fn freerdp_set_io_callbacks(context: *mut Context, io: *const TransportIo) -> i32;
    fn transport_get_context(transport: *mut c_void) -> *mut Context;
    fn freerdp_channels_get_id_by_name(
        instance: *mut Instance,
        name: *const std::ffi::c_char,
    ) -> u16;
    fn Stream_New(buffer: *mut u8, size: usize) -> *mut HostStream;
    fn Stream_Free(stream: *mut HostStream, free: i32);
}
static HOOKS: OnceLock<Mutex<HashMap<usize, Arc<Mutex<Hook>>>>> = OnceLock::new();
pub fn enabled() -> bool {
    std::env::var("FNRDP_UDP").as_deref() != Ok("0")
}
fn hooks() -> &'static Mutex<HashMap<usize, Arc<Mutex<Hook>>>> {
    HOOKS.get_or_init(|| Mutex::new(HashMap::new()))
}
/// Read-only UI snapshot through the existing Rust/Qt JSON bridge. Do not wait
/// on a protocol callback from the UI thread during a transport handshake.
pub fn client_transport() -> Option<&'static str> {
    let clients = hooks()
        .try_lock()
        .ok()?
        .values()
        .cloned()
        .collect::<Vec<_>>();
    for state in clients {
        let h = state.try_lock().ok()?;
        if !h.server {
            return Some(
                if h.migrated && h.tunnel.as_ref().is_some_and(|t| t.bound()) {
                    "TCP + UDP (TLS)"
                } else {
                    "TCP"
                },
            );
        }
    }
    Some("TCP")
}
fn find(context: *mut Context) -> Option<Arc<Mutex<Hook>>> {
    hooks().lock().ok()?.get(&(context as usize)).cloned()
}
fn feedback_pdu(id: u32, feedback: &[u8]) -> Option<Vec<u8>> {
    let (kind, _, body) = crate::native_graphics::parse(feedback)?;
    if kind != crate::native_graphics::ACK || ![4, 16].contains(&body.len()) {
        return None;
    }
    let (flag, count) = if id <= 255 { (0, 1) } else if id <= 65535 { (1, 2) } else { (2, 4) };
    let mut bytes = vec![0x30 | flag];
    bytes.extend_from_slice(&id.to_le_bytes()[..count]);
    bytes.extend_from_slice(feedback);
    Some(bytes)
}
/// A cumulative native frame ACK is idempotent. Mirror only that tiny message
/// on the already authenticated TLS/TCP connection, so a missing reverse UDP
/// source packet cannot hold all later ACKs and stop forward desktop capture.
/// Keep the normal DVC write as well for older hosts and UDP/TCP path diversity.
pub(crate) fn native_feedback(context: *mut Context, feedback: &[u8]) -> bool {
    let Some(state) = find(context) else { return false };
    let h = state.lock().unwrap();
    if h.server || !h.migrated { return false; }
    let (Some(native), Some(channel)) = (h.native_graphics, h.channel) else { return false };
    if !h.migrated_channels.contains(&native) { return false; }
    let Some(bytes) = feedback_pdu(native, feedback) else { return false };
    let (send, owner) = (h.send, h.owner as *mut c_void);
    drop(h);
    unsafe { send(owner, channel, bytes.as_ptr(), bytes.len()) != 0 }
}
struct Hook {
    bulk: Arc<Mutex<bulk::Flow>>,
    owner: usize,
    server: bool,
    original: TransportIo,
    send: Send,
    receive: Receive,
    certificate: Option<(String, String)>,
    remote: Option<std::net::SocketAddr>,
    runtime: Option<PathBuf>,
    tunnel: Option<tunnel::Tunnel>,
    channel: Option<u16>,
    graphics: Option<u32>,
    native_graphics: Option<u32>,
    migrated_channels: HashSet<u32>,
    migrated: bool,
    sync_sent: bool,
    sync_received: bool,
    failed: bool,
    message_channel: Option<u16>,
    request_id: Option<u32>,
    offer: Option<tunnel::Config>,
    probe: probe::Probe,
    response_seen: bool,
    response_ready: bool,
    response_template: Option<Vec<u8>>,
    tcp_transport: usize,
    client_initiator: Option<[u8; 2]>,
    bootstrap_reply: Option<Vec<u8>>,
}
pub struct Session {
    context: usize,
}
impl Session {
    pub fn traffic(&self) -> Option<(u64, u64)> {
        let state = find(self.context as *mut Context)?;
        let hook = state.lock().ok()?;
        hook.tunnel.as_ref().map(|t| t.traffic())
    }
    pub unsafe fn server(peer: *mut HostPeer, credentials: &str, runtime: Option<PathBuf>) -> Option<Self> {
        if !enabled() && std::env::var("FNRDP_HOST_GRAPHICS_BULK").as_deref() == Ok("0") {
            return None;
        }
        unsafe {
            Self::attach(
                (*peer).context,
                peer.cast(),
                true,
                (*peer).SendChannelData?,
                (*peer).ReceiveChannelData?,
                Some((
                    format!("{credentials}/certificate"),
                    format!("{credentials}/key"),
                )),
                None,
                runtime,
            )
        }
    }
    pub unsafe fn client(context: *mut Context) -> Option<Self> {
        unsafe { Self::recover_client(context, false) }
    }
    /// Rebuild the negotiated tunnel and all DVC routes for one new connection.
    /// A confirmed UDP failure affects only this connection's TCP recovery.
    pub unsafe fn recover_client(context: *mut Context, udp_failed: bool) -> Option<Self> {
        unsafe {
            let settings = (*context).settings;
            // Never leave FreeRDP advertising its unimplemented UDP path on a
            // connection for which our transport cannot attach.
            freerdp_settings_set_bool(settings, FreeRDP_SupportMultitransport, 0);
            freerdp_settings_set_uint32(settings, FreeRDP_MultitransportFlags, 0);
            if udp_failed
                || !enabled()
                || freerdp_settings_get_bool(settings, FreeRDP_GatewayEnabled) != 0
            {
                if udp_failed {
                    eprintln!("UDP failed; recovering this connection over TCP");
                }
                return None;
            }
            let hostname = freerdp_settings_get_string(settings, FreeRDP_ServerHostname);
            if hostname.is_null() {
                return None;
            }
            let port = freerdp_settings_get_uint32(settings, FreeRDP_ServerPort) as u16;
            let remote = (CStr::from_ptr(hostname).to_str().ok()?, port)
                .to_socket_addrs()
                .ok()?
                .find(|a| a.is_ipv4())?;
            let instance = (*context).instance;
            Self::attach(
                context,
                instance.cast(),
                false,
                (*instance).SendChannelData?,
                (*instance).ReceiveChannelData?,
                None,
                Some(remote),
                None,
            )
        }
    }
    // Mirrors the public FreeRDP callback pair plus the role's TLS endpoint.
    #[allow(clippy::too_many_arguments)]
    unsafe fn attach(
        context: *mut Context,
        owner: *mut c_void,
        server: bool,
        send: Send,
        receive: Receive,
        certificate: Option<(String, String)>,
        remote: Option<std::net::SocketAddr>,
        runtime: Option<PathBuf>,
    ) -> Option<Self> {
        unsafe {
            let original = *freerdp_get_io_callbacks(context).as_ref()?;
            let state = Hook {
                bulk: Arc::new(Mutex::new(bulk::Flow::default())),
                owner: owner as usize,
                server,
                original,
                send,
                receive,
                certificate,
                remote,
                runtime,
                tunnel: None,
                channel: None,
                graphics: None,
                native_graphics: None,
                migrated_channels: HashSet::new(),
                migrated: false,
                sync_sent: false,
                sync_received: false,
                failed: false,
                message_channel: None,
                request_id: None,
                offer: None,
                probe: probe::Probe::new(Instant::now()),
                response_seen: false,
                response_ready: false,
                response_template: None,
                tcp_transport: 0,
                client_initiator: None,
                bootstrap_reply: None,
            };
            let mut io = original;
            io.ReadPdu = Some(read);
            io.WritePdu = Some(write);
            if freerdp_set_io_callbacks(context, &io) == 0 {
                return None;
            }
            hooks()
                .lock()
                .ok()?
                .insert(context as usize, Arc::new(Mutex::new(state)));
            if server {
                let peer = owner.cast::<HostPeer>();
                (*peer).SendChannelData = Some(send_server);
                (*peer).ReceiveChannelData = Some(receive_server);
            } else {
                let instance = owner.cast::<Instance>();
                (*instance).SendChannelData = Some(send_client);
                (*instance).ReceiveChannelData = Some(receive_client);
            }
            let udp = enabled();
            freerdp_settings_set_bool((*context).settings, FreeRDP_SupportMultitransport, i32::from(udp));
            // UDP FECR + Soft-Sync. UDP_PREFERRED (0x100) additionally promises
            // static-channel tunneling, which the system FreeRDP channel
            // manager does not implement. Advertising it makes Windows move
            // cliprdr/rdpsnd/rdpdr into missing DVC listeners and abort UDP.
            // Keep those channels on TCP while migrating graphics over UDP.
            freerdp_settings_set_uint32((*context).settings, FreeRDP_MultitransportFlags, if udp {0x201} else {0});
            if udp {
                eprintln!("Encrypted UDP hooks ready ({})", if server { "host" } else { "client" });
            } else {
                eprintln!("Standard graphics compression hooks ready (TCP)");
            }
            Some(Self {
                context: context as usize,
            })
        }
    }
    /// Poll inbound DVCs on their owning FreeRDP session thread.
    pub fn ready(&self)->Option<Arc<crate::event::Ready>> {
        let state=find(self.context as *mut Context)?;let h=state.lock().ok()?;
        if !(if h.server {h.sync_received}else{h.migrated}) {return None;}
        Some(h.tunnel.as_ref()?.ready())
    }
    pub fn poll(&self, graphics_ready: bool) -> bool {
        let Some(state) = find(self.context as *mut Context) else {
            return true;
        };
        let mut h = state.lock().unwrap();
        if h.failed {
            return false;
        }
        if h.tunnel.as_ref().is_some_and(|t| t.closed()) {
            if h.migrated {
                eprintln!("RDP UDP path lost; reconnecting over TCP");
                return false;
            }
            h.tunnel = None;
            if !h.server {
                h.probe.failed(Instant::now());
                eprintln!(
                    "UDP availability attempt failed ({}/3); desktop stays on TCP",
                    h.probe.failures_count()
                );
                if h.probe.exhausted() {
                    h.offer = None;
                    eprintln!(
                        "UDP unavailable after three attempts; TCP retained until reconnection"
                    );
                }
            }
        }
        if !h.server
            && h.tunnel.is_none()
            && h.probe.due(Instant::now())
            && let Some(config) = h.offer.clone()
        {
            eprintln!(
                "Background UDP availability attempt {}/3",
                h.probe.attempt()
            );
            h.tunnel = tunnel::Tunnel::new(config);
            if h.tunnel.is_none() {
                h.probe.failed(Instant::now());
            }
        }
        if !h.server
            && !h.response_ready
            && (h.tunnel.as_ref().is_some_and(|t| t.bound()) || h.probe.exhausted())
            && let Some(mut bytes) = h.response_template.take()
        {
            if let Some(at) = response(&bytes, h.message_channel, h.request_id) {
                let success = h.tunnel.as_ref().is_some_and(|t| t.bound());
                if success {
                    bytes[at..at + 4].fill(0);
                }
                let transport = h.tcp_transport as *mut c_void;
                let write = h.original.WritePdu;
                drop(h);
                let sent = unsafe { write_packet(transport, write, &bytes) };
                h = state.lock().unwrap();
                if !sent {
                    return false;
                }
                h.response_ready = success;
                h.offer = None;
                if success {
                    eprintln!(
                        "UDP available in background; requesting graphics handover without reconnecting TCP"
                    );
                }
            }
        }
        let mut incoming = Vec::new();
        let receive_ready = if h.server {
            h.sync_received
        } else {
            h.migrated
        };
        if receive_ready && let Some(tunnel) = &h.tunnel {
            while let Ok(data) = tunnel.inbound.try_recv() {
                incoming.push(data);
            }
        }
        let (owner, channel, receive) = (h.owner as *mut c_void, h.channel, h.receive);
        let sync = h.server
            && graphics_ready
            && !h.sync_sent
            && h.response_ready
            && h.graphics.is_some()
            && h.tunnel.as_ref().is_some_and(|t| t.bound());
        let request = if sync {
            h.sync_sent = true;
            h.migrated = true;
            let graphics = h.graphics.unwrap();
            h.migrated_channels.insert(graphics);
            if let Some(native) = h.native_graphics {
                h.migrated_channels.insert(native);
            }
            let mut bytes = vec![0x80, 0];
            bytes.extend_from_slice(
                &(if h.native_graphics.is_some() {
                    22u32
                } else {
                    18u32
                })
                .to_le_bytes(),
            );
            bytes.extend_from_slice(&3u16.to_le_bytes());
            bytes.extend_from_slice(&1u16.to_le_bytes());
            bytes.extend_from_slice(&1u32.to_le_bytes());
            bytes.extend_from_slice(
                &(if h.native_graphics.is_some() {
                    2u16
                } else {
                    1u16
                })
                .to_le_bytes(),
            );
            bytes.extend_from_slice(&h.graphics.unwrap().to_le_bytes());
            if let Some(native) = h.native_graphics {
                bytes.extend_from_slice(&native.to_le_bytes());
            }
            channel.map(|id| (h.send, id, bytes))
        } else {
            None
        };
        drop(h);
        if let Some((send, id, bytes)) = request {
            if unsafe { send(owner, id, bytes.as_ptr(), bytes.len()) } == 0 {
                return false;
            }
            eprintln!("RDP graphics migration to encrypted UDP requested");
        }
        for data in incoming {
            let Some(channel) = channel else { return false };
            // Windows may first flush TCP with an empty list, then create
            // additional DVCs directly on UDP. Their CREATE responses and
            // subsequent lifecycle/data messages must use the same tunnel.
            if let Some((command, _, at)) = dynamic(&data) {
                let mut h = state.lock().unwrap();
                if !h.server && matches!(command, 1 | 2 | 3 | 4 | 6 | 7) {
                    if !observe_route(&mut h.migrated_channels, &data, true) {
                        return false;
                    }
                    if command == 1 && std::env::var_os("FNRDP_TRACE").is_some() {
                        if let Some(name) = data.get(at..).filter(|n| n.len() <= 128) {
                            eprintln!("RDP UDP CREATE name: {:?}", String::from_utf8_lossy(name));
                        }
                    }
                }
            }
            if unsafe { receive(owner, channel, data.as_ptr(), data.len(), 3, data.len()) } == 0 {
                return false;
            }
        }
        true
    }
    pub fn active(&self) -> bool {
        find(self.context as *mut Context).is_some_and(|h| h.lock().unwrap().migrated)
    }
    pub fn migration_pending(&self) -> bool {
        find(self.context as *mut Context).is_some_and(|h| {
            let h = h.lock().unwrap();
            h.server
                && !h.sync_sent
                && h.graphics.is_some()
                && h.tunnel.as_ref().is_some_and(|t| t.bound())
        })
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let state = hooks().lock().unwrap().remove(&self.context);
        if let Some(state) = state {
            let flow = state.lock().unwrap().bulk.clone();
            let _bulk = flow.lock().unwrap();
            let h = state.lock().unwrap();
            unsafe {
                freerdp_set_io_callbacks(self.context as *mut Context, &h.original);
                if h.server {
                    let peer = h.owner as *mut HostPeer;
                    (*peer).SendChannelData = Some(h.send);
                    (*peer).ReceiveChannelData = Some(h.receive);
                } else {
                    let instance = h.owner as *mut Instance;
                    (*instance).SendChannelData = Some(h.send);
                    (*instance).ReceiveChannelData = Some(h.receive);
                }
            }
        }
    }
}
fn message(bytes: &[u8]) -> Option<(u16, usize, u16)> {
    if usize::from(u16::from_be_bytes(bytes.get(2..4)?.try_into().ok()?)) != bytes.len() {
        return None;
    }
    if bytes.get(..2)? != [3, 0] || bytes.get(7).is_none_or(|b| *b != 0x68 && *b != 0x64) {
        return None;
    }
    let mut at = 14;
    if bytes.get(13)? & 128 != 0 {
        at += 1;
    }
    let flags = u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?);
    let channel = u16::from_be_bytes(bytes.get(10..12)?.try_into().ok()?);
    Some((flags, at + 4, channel))
}
fn response(bytes: &[u8], channel: Option<u16>, request: Option<u32>) -> Option<usize> {
    let (flags, at, id) = message(bytes)?;
    (flags == 4
        && channel == Some(id)
        && bytes.len() == at + 8
        && request == Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?)))
    .then_some(at + 4)
}
// This packet is delivered only to the local FreeRDP server state machine,
// never to the wire. It releases its unconditional UDP bootstrap wait so the
// TCP desktop can run while the real, single client response is still pending.
fn bootstrap_reply(request: &[u8], initiator: Option<[u8; 2]>) -> Option<Vec<u8>> {
    let (flags, at, _) = message(request)?;
    if flags != 2 || request.len() != at + 24 {
        return None;
    }
    let mut bytes = request[..at].to_vec();
    bytes[7] = 0x64;
    bytes[8..10].copy_from_slice(&initiator?);
    bytes[at - 4..at].copy_from_slice(&[4, 0, 0, 0]);
    if bytes[13] & 128 != 0 {
        bytes[13..15].copy_from_slice(&[0x80, 12]);
    } else {
        bytes[13] = 12;
    }
    bytes.extend_from_slice(&request[at..at + 4]);
    bytes.extend_from_slice(&0x80004004u32.to_le_bytes());
    let length = u16::try_from(bytes.len()).ok()?;
    bytes[2..4].copy_from_slice(&length.to_be_bytes());
    Some(bytes)
}
unsafe fn stream<'a>(s: *mut TransportStream, written: bool) -> Option<&'a mut [u8]> {
    unsafe {
        let s = s.as_ref()?;
        if s.buffer.is_null() || s.capacity < 4 {
            return None;
        }
        let length = if written {
            s.pointer.offset_from(s.buffer).try_into().ok()?
        } else {
            s.length
        };
        if !(4..=4 * 1024 * 1024).contains(&length) || length > s.capacity {
            return None;
        }
        Some(std::slice::from_raw_parts_mut(s.buffer, length))
    }
}
unsafe fn write_packet(
    transport: *mut c_void,
    write: Option<unsafe extern "C" fn(*mut c_void, *mut TransportStream) -> i32>,
    bytes: &[u8],
) -> bool {
    unsafe {
        let s = Stream_New(ptr::null_mut(), bytes.len()).cast::<TransportStream>();
        if s.is_null() {
            return false;
        }
        ptr::copy_nonoverlapping(bytes.as_ptr(), (*s).buffer, bytes.len());
        (*s).pointer = (*s).buffer.add(bytes.len());
        (*s).length = bytes.len();
        let sent = write.is_some_and(|write| write(transport, s) > 0);
        Stream_Free(s.cast(), 1);
        sent
    }
}
unsafe extern "C" fn read(transport: *mut c_void, s: *mut TransportStream) -> i32 {
    unsafe {
        let context = transport_get_context(transport);
        let Some(state) = find(context) else {
            return -1;
        };
        let original = state.lock().unwrap().original.ReadPdu;
        loop {
            let result = original.map_or(-1, |read| read(transport, s));
            if result == 0 {
                let mut h = state.lock().unwrap();
                if h.server
                    && !h.response_seen
                    && let Some(bytes) = h.bootstrap_reply.take()
                {
                    // The system backend otherwise blocks TCP activation on UDP.
                    // Complete only its local bootstrap wait; the wire offer stays
                    // pending until the client's bounded availability probe ends.
                    if (*s).capacity < bytes.len() {
                        return -1;
                    }
                    ptr::copy_nonoverlapping(bytes.as_ptr(), (*s).buffer, bytes.len());
                    (*s).pointer = (*s).buffer;
                    (*s).length = bytes.len();
                    h.response_seen = true;
                    eprintln!("TCP desktop bootstrap released while UDP remains pending");
                    return bytes.len() as i32;
                }
            }
            if result > 0
                && let Some(bytes) = stream(s, false)
            {
                let mut h = state.lock().unwrap();
                if h.server && message(bytes).is_some() && bytes[7] == 0x64 {
                    h.client_initiator = Some(bytes[8..10].try_into().unwrap());
                }
                if h.server
                    && let Some(at) = response(bytes, h.message_channel, h.request_id)
                {
                    h.response_ready = bytes[at..at + 4] == [0; 4];
                    if !h.response_ready {
                        // E_ABORT is the client's final result, including older
                        // clients without background probing. Remove its pending
                        // routing entry so it cannot make another account ambiguous.
                        h.tunnel = None;
                    }
                    let duplicate = h.response_seen;
                    h.response_seen = true;
                    h.bootstrap_reply = None;
                    if duplicate {
                        // FreeRDP's default handler always re-enters activation.
                        // Late soft-sync success belongs only to our live tunnel.
                        (*s).pointer = (*s).buffer;
                        (*s).length = 0;
                        continue;
                    }
                }
            }
            if result > 0
                && let Some(bytes) = stream(s, false)
                && let Some((2, at, channel)) = message(bytes)
            {
                let Some(payload) = bytes.get(at..at + 24) else {
                    return result;
                };
                if payload[4..6] != [1, 0] {
                    return result;
                }
                let mut h = state.lock().unwrap();
                if !h.server && h.request_id.is_none() {
                    h.message_channel = Some(channel);
                    h.request_id = Some(u32::from_le_bytes(payload[..4].try_into().unwrap()));
                    let mut key = ptr::null();
                    let mut length = 0;
                    if h.original
                        .GetPublicKey
                        .is_some_and(|get| get(transport, &mut key, &mut length) != 0)
                        && !key.is_null()
                        && (1..=16384).contains(&length)
                    {
                        eprintln!("RDP server offered reliable UDP");
                        let pin = std::slice::from_raw_parts(key, length as usize).to_vec();
                        let config = tunnel::Config {
                            request: u32::from_le_bytes(payload[..4].try_into().unwrap()),
                            cookie: payload[8..24].try_into().unwrap(),
                            certificate: None,
                            pin: Some(pin),
                            remote: h.remote,
                            runtime: None,
                        };
                        h.offer = Some(config.clone());
                        eprintln!("UDP availability attempt 1/3");
                        h.tunnel = tunnel::Tunnel::new(config);
                        if h.tunnel.is_none() {
                            h.probe.failed(Instant::now());
                        }
                    }
                }
            }
            return result;
        }
    }
}
unsafe extern "C" fn write(transport: *mut c_void, s: *mut TransportStream) -> i32 {
    unsafe {
        let context = transport_get_context(transport);
        let Some(state) = find(context) else {
            return -1;
        };
        let mut h = state.lock().unwrap();
        if let Some(bytes) = stream(s, true)
            && let Some((flags, at, channel)) = message(bytes)
        {
            if h.server
                && flags == 2
                && h.request_id.is_none()
                && bytes.len() == at + 24
                && bytes.get(at + 4..at + 6) == Some(&[1, 0])
                && let Some(payload) = bytes.get(at..at + 24)
            {
                h.message_channel = Some(channel);
                h.request_id = Some(u32::from_le_bytes(payload[..4].try_into().unwrap()));
                h.bootstrap_reply = bootstrap_reply(bytes, h.client_initiator);
                h.tunnel = tunnel::Tunnel::new(tunnel::Config {
                    request: u32::from_le_bytes(payload[..4].try_into().unwrap()),
                    cookie: payload[8..24].try_into().unwrap(),
                    certificate: h.certificate.clone(),
                    pin: None,
                    remote: None,
                    runtime: h.runtime.clone(),
                });
                eprintln!("UDP worker started: {}", h.tunnel.is_some());
            } else if !h.server
                && let Some(offset) = response(bytes, h.message_channel, h.request_id)
            {
                h.tcp_transport = transport as usize;
                if h.tunnel
                    .as_ref()
                    .is_some_and(|t| t.wait(Duration::from_millis(2000)))
                {
                    bytes[offset..offset + 4].fill(0);
                    h.response_ready = true;
                    h.offer = None;
                } else {
                    h.response_template = Some(bytes.to_vec());
                    // E_ABORT is final only after three failed availability
                    // attempts. Let the caller continue TCP reads meanwhile.
                    return bytes.len() as i32;
                }
            }
        }
        let write = h.original.WritePdu;
        drop(h);
        write.map_or(-1, |write| write(transport, s))
    }
}
fn dynamic(bytes: &[u8]) -> Option<(u8, u32, usize)> {
    let header = *bytes.first()?;
    let count = match header & 3 {
        0 => 1,
        1 => 2,
        2 => 4,
        _ => return None,
    };
    let mut id = [0; 4];
    id[..count].copy_from_slice(bytes.get(1..1 + count)?);
    Some((header >> 4, u32::from_le_bytes(id), 1 + count))
}
fn observe_route(channels: &mut HashSet<u32>, bytes: &[u8], udp: bool) -> bool {
    if let Some((command, id, _)) = dynamic(bytes) {
        if udp && matches!(command, 1 | 2 | 3 | 4 | 6 | 7) {
            if !channels.contains(&id) && channels.len() >= 4096 {
                return false;
            }
            channels.insert(id);
        } else if command == 1 {
            // Windows reuses failed/closed DVC IDs. A new CREATE on TCP must
            // receive its response on TCP, even if an earlier channel with
            // that numeric ID used UDP. Otherwise DisplayControl and other
            // resources can stall indefinitely after a session restart.
            channels.remove(&id);
        }
    }
    true
}
// A reliable tunnel can carry several DVCs. Windows need not list only GFX.
// Unknown transports are recovered over TCP instead of acknowledging a route
// which we cannot deliver. All lengths are checked before channel IDs are read.
fn soft_sync(bytes: &[u8]) -> Option<HashSet<u32>> {
    if bytes.len() < 10
        || bytes[..2] != [0x80, 0]
        || u32::from_le_bytes(bytes[2..6].try_into().ok()?) as usize != bytes.len() - 2
        || bytes[6] & 1 == 0
        || bytes[6] & !3 != 0
        || bytes[7] != 0
    {
        return None;
    }
    let tunnels = u16::from_le_bytes(bytes[8..10].try_into().ok()?);
    if bytes[6] & 2 == 0 {
        return (tunnels == 0 && bytes.len() == 10).then(HashSet::new);
    }
    if tunnels != 1 {
        return None;
    }
    if bytes.get(10..14)? != 1u32.to_le_bytes() {
        return None;
    }
    let count = usize::from(u16::from_le_bytes(bytes.get(14..16)?.try_into().ok()?));
    if count > 256 || bytes.len() != 16 + count * 4 {
        return None;
    }
    Some(
        bytes[16..]
            .chunks_exact(4)
            .map(|id| u32::from_le_bytes(id.try_into().unwrap()))
            .collect(),
    )
}
unsafe fn send_channel(
    context: *mut Context,
    owner: *mut c_void,
    channel: u16,
    data: *const u8,
    length: usize,
) -> i32 {
    unsafe {
        let Some(state) = find(context) else { return 0 };
        let mut h = state.lock().unwrap();
        if length > 0 && length <= 16384 && !data.is_null() {
            let bytes = std::slice::from_raw_parts(data, length);
            if let Some((cmd, id, at)) = dynamic(bytes) {
                if h.server
                    && cmd == 1
                    && bytes
                        .get(at..)
                        .is_some_and(|name| name == b"Microsoft::Windows::RDS::Graphics\0")
                {
                    h.bulk = Arc::new(Mutex::new(bulk::Flow::default()));
                    h.graphics = Some(id);
                    h.channel = Some(channel);
                }
                if h.server
                    && cmd == 1
                    && bytes.get(at..) == Some(crate::native_graphics::NAME.to_bytes_with_nul())
                {
                    h.native_graphics = Some(id);
                    if h.migrated {
                        h.sync_sent = false;
                    }
                }
                if h.server && h.graphics == Some(id) && h.channel == Some(channel)
                    && matches!(cmd, 2 | 3)
                    && std::env::var("FNRDP_HOST_GRAPHICS_BULK").as_deref() != Ok("0")
                {
                    let flow = h.bulk.clone();
                    drop(h);
                    // Compression can take several milliseconds on a busy
                    // software host. Serialize graphics with its own lock,
                    // leaving audio, input and TCP IO free to progress.
                    let mut bulk = flow.lock().unwrap();
                    let packets = bulk.push(bytes, id);
                    let mut h = state.lock().unwrap();
                    if !Arc::ptr_eq(&h.bulk, &flow) || h.graphics != Some(id) || h.channel != Some(channel) {
                        return 0;
                    }
                    let udp = h.migrated && h.migrated_channels.contains(&id);
                    if udp {
                        let sent = packets.iter().all(|p|h.tunnel.as_ref().is_some_and(|t|t.send(p)));
                        if !sent {h.failed=true;}
                        return i32::from(sent);
                    }
                    let send=h.send;drop(h);
                    return i32::from(packets.iter().all(|p|send(owner,channel,p.as_ptr(),p.len())!=0));
                }
                if h.channel == Some(channel)
                    && h.migrated_channels.contains(&id)
                    && matches!(cmd, 1 | 2 | 3 | 4 | 6 | 7)
                    && h.migrated
                {
                    let sent = h.tunnel.as_ref().is_some_and(|t| t.send(bytes));
                    if cmd == 1 && std::env::var_os("FNRDP_TRACE").is_some() {
                        eprintln!("RDP UDP CREATE reply channel {id}: {sent}");
                    }
                    if !sent {
                        h.failed = true;
                    }
                    return i32::from(sent);
                }
            }
        }
        let send = h.send;
        drop(h);
        send(owner, channel, data, length)
    }
}
unsafe fn receive_channel(
    context: *mut Context,
    owner: *mut c_void,
    channel: u16,
    data: *const u8,
    length: usize,
    flags: u32,
    total: usize,
) -> i32 {
    unsafe {
        let Some(state) = find(context) else { return 0 };
        let mut h = state.lock().unwrap();
        if !h.server && h.channel.is_none() {
            let id = freerdp_channels_get_id_by_name(owner.cast(), c"drdynvc".as_ptr());
            if id != 0 && id != u16::MAX {
                h.channel = Some(id);
            }
        }
        if flags & 3 == 3 && (1..=16384).contains(&length) && !data.is_null() {
            let bytes = std::slice::from_raw_parts(data, length);
            if !h.server && let Some((command, id, at)) = dynamic(bytes) {
                if command == 1 {
                    if bytes.get(at..) == Some(crate::native_graphics::NAME.to_bytes_with_nul()) {
                        h.native_graphics = Some(id);
                    } else if h.native_graphics == Some(id) {
                        h.native_graphics = None;
                    }
                } else if command == 4 && h.native_graphics == Some(id) {
                    h.native_graphics = None;
                }
            }
            if !h.server
                && let Some((1, id, at)) = dynamic(bytes)
                && bytes
                    .get(at..)
                    .is_some_and(|name| name == b"Microsoft::Windows::RDS::Graphics\0")
            {
                h.graphics = Some(id);
                h.channel = Some(channel);
            }
            if h.channel == Some(channel) {
                if !h.server {
                    observe_route(&mut h.migrated_channels, bytes, false);
                }
                if h.server && bytes[0] == 0x90 {
                    h.sync_received = true;
                    eprintln!("RDP graphics now using encrypted UDP transport");
                    return 1;
                }
                if !h.server && bytes[0] == 0x80 {
                    let Some(channels) =
                        soft_sync(bytes).filter(|_| h.tunnel.as_ref().is_some_and(|t| t.bound()))
                    else {
                        eprintln!("Unsupported UDP migration request; recovering over TCP");
                        h.failed = true;
                        return 1;
                    };
                    h.migrated_channels = channels;
                    h.migrated = true;
                    let send = h.send;
                    drop(h);
                    let response = [0x90, 0, 1, 0, 0, 0, 1, 0, 0, 0];
                    return send(owner, channel, response.as_ptr(), response.len());
                }
            }
        }
        let receive = h.receive;
        drop(h);
        receive(owner, channel, data, length, flags, total)
    }
}
unsafe extern "C" fn send_server(
    owner: *mut c_void,
    channel: u16,
    data: *const u8,
    length: usize,
) -> i32 {
    unsafe {
        send_channel(
            (*(owner.cast::<HostPeer>())).context,
            owner,
            channel,
            data,
            length,
        )
    }
}
unsafe extern "C" fn send_client(
    owner: *mut c_void,
    channel: u16,
    data: *const u8,
    length: usize,
) -> i32 {
    unsafe {
        send_channel(
            (*(owner.cast::<Instance>())).context,
            owner,
            channel,
            data,
            length,
        )
    }
}
unsafe extern "C" fn receive_server(
    owner: *mut c_void,
    channel: u16,
    data: *const u8,
    length: usize,
    flags: u32,
    total: usize,
) -> i32 {
    unsafe {
        receive_channel(
            (*(owner.cast::<HostPeer>())).context,
            owner,
            channel,
            data,
            length,
            flags,
            total,
        )
    }
}
unsafe extern "C" fn receive_client(
    owner: *mut c_void,
    channel: u16,
    data: *const u8,
    length: usize,
    flags: u32,
    total: usize,
) -> i32 {
    unsafe {
        receive_channel(
            (*(owner.cast::<Instance>())).context,
            owner,
            channel,
            data,
            length,
            flags,
            total,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn graphics_compression_cannot_hold_up_static_audio_or_control_channels() {
        use std::{sync::mpsc, thread};
        unsafe extern "C" fn sent(_: *mut c_void, _: u16, _: *const u8, _: usize) -> i32 { 1 }
        unsafe {
            let mut entry: Entry = zero();
            entry.Size = std::mem::size_of::<Entry>() as u32;
            entry.Version = RDP_CLIENT_INTERFACE_VERSION;
            entry.ContextSize = std::mem::size_of::<ClientContext>() as u32;
            let context = freerdp_client_context_new(&mut entry);
            assert!(!context.is_null());
            assert_ne!(freerdp_settings_set_string((*context).settings, FreeRDP_ServerHostname, c"127.0.0.1".as_ptr()), 0);
            freerdp_settings_set_uint32((*context).settings, FreeRDP_ServerPort, 3389);
            let session = Session::client(context).unwrap();
            let state = find(context).unwrap();
            let (flow, original) = {
                let mut h = state.lock().unwrap();
                let original = h.send;
                h.server = true;
                h.send = sent;
                h.graphics = Some(7);
                h.channel = Some(100);
                (h.bulk.clone(), original)
            };
            let guard = flow.lock().unwrap();
            let address = context as usize;
            let graphics = thread::spawn(move || {
                let mut packet = vec![0x30, 7, 0xe0, 4];
                packet.extend_from_slice(&[0; 512]);
                send_channel(address as *mut Context, ptr::null_mut(), 100, packet.as_ptr(), packet.len())
            });
            let deadline = Instant::now() + Duration::from_secs(2);
            while Arc::strong_count(&flow) < 3 && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(1));
            }
            let waiting = Arc::strong_count(&flow) >= 3;
            let (tx, rx) = mpsc::sync_channel(1);
            let audio = thread::spawn(move || {
                let bytes = [0; 16];
                let result = send_channel(address as *mut Context, ptr::null_mut(), 200, bytes.as_ptr(), bytes.len());
                tx.send(result).unwrap();
            });
            let result = rx.recv_timeout(Duration::from_millis(500));
            drop(guard);
            let graphics_result = graphics.join().unwrap();
            audio.join().unwrap();
            {
                let mut h = state.lock().unwrap();
                h.server = false;
                h.send = original;
            }
            drop(session);
            freerdp_client_context_free(context);
            assert!(waiting, "Graphics must actually be waiting on its compression lock");
            assert_eq!(graphics_result, 1);
            assert_eq!(result.unwrap(), 1, "Audio must complete before graphics compression is released");
        }
    }
    #[test]
    fn tcp_feedback_is_one_complete_native_ack_for_every_dynamic_id_width() {
        use crate::native_graphics::{packet, ACK, FRAME_H264_SPLIT, PROBE};
        for id in [0, 1, 255, 256, 65535, 65536, u32::MAX] {
            for length in [4, 16] {
                let feedback = packet(ACK, 123, &vec![9; length]);
                let pdu = feedback_pdu(id, &feedback).unwrap();
                let (command, channel, at) = dynamic(&pdu).unwrap();
                assert_eq!((command, channel), (3, id));
                assert_eq!(&pdu[at..], feedback);
            }
        }
        for feedback in [packet(FRAME_H264_SPLIT, 123, &[0; 16]),
            packet(PROBE, 123, &[]), packet(ACK, 123, &[0; 20]), vec![0; 28]] {
            assert!(feedback_pdu(7, &feedback).is_none());
        }
    }
    #[test]
    fn local_bootstrap_release_preserves_request_binding_and_rejects_bad_packets() {
        for wide in [false, true] {
            let mut request = vec![3, 0, 0, 0, 2, 0xf0, 0x80, 0x68, 0, 1, 3, 0xef, 0x70];
            if wide {
                request.extend_from_slice(&[0x80, 28]);
            } else {
                request.push(28);
            }
            request.extend_from_slice(&[2, 0, 0, 0]);
            request.extend_from_slice(&27u32.to_le_bytes());
            request.extend_from_slice(&[1, 0, 0, 0]);
            request.extend_from_slice(&[9; 16]);
            let length = request.len() as u16;
            request[2..4].copy_from_slice(&length.to_be_bytes());
            let reply = bootstrap_reply(&request, Some([0, 7])).unwrap();
            assert_eq!(reply[7], 0x64);
            assert_eq!(&reply[8..10], &[0, 7]);
            let at = response(&reply, Some(1007), Some(27)).unwrap();
            assert_eq!(&reply[at..], &0x80004004u32.to_le_bytes());
            assert!(bootstrap_reply(&request, None).is_none());
            for end in 0..request.len() {
                assert!(bootstrap_reply(&request[..end], Some([0, 7])).is_none());
            }
            request[7] = 0;
            assert!(bootstrap_reply(&request, Some([0, 7])).is_none());
        }
    }
    #[test]
    fn reconnect_rearms_hooks_and_clears_old_udp_routes_without_affecting_other_sessions() {
        unsafe {
            let mut entry: Entry = zero();
            entry.Size = std::mem::size_of::<Entry>() as u32;
            entry.Version = RDP_CLIENT_INTERFACE_VERSION;
            entry.ContextSize = std::mem::size_of::<ClientContext>() as u32;
            let context = freerdp_client_context_new(&mut entry);
            let other = freerdp_client_context_new(&mut entry);
            assert!(!context.is_null() && !other.is_null());
            for ctx in [context, other] {
                assert_ne!(
                    freerdp_settings_set_string(
                        (*ctx).settings,
                        FreeRDP_ServerHostname,
                        c"127.0.0.1".as_ptr()
                    ),
                    0
                );
                freerdp_settings_set_uint32((*ctx).settings, FreeRDP_ServerPort, 3389);
            }
            let original_read = (*freerdp_get_io_callbacks(context)).ReadPdu.unwrap() as usize;
            let original_send = (*(*context).instance).SendChannelData.unwrap() as usize;
            let unaffected = Session::client(other).unwrap();
            let first = Session::client(context).unwrap();
            {
                let state = find(context).unwrap();
                let mut hook = state.lock().unwrap();
                hook.migrated = true;
                hook.migrated_channels.insert(7);
                hook.request_id = Some(42);
                hook.failed = true;
            }
            drop(first);
            assert_eq!(
                (*freerdp_get_io_callbacks(context)).ReadPdu.unwrap() as usize,
                original_read
            );
            assert_eq!(
                (*(*context).instance).SendChannelData.unwrap() as usize,
                original_send
            );
            assert!(Session::recover_client(context, true).is_none());
            assert_eq!(
                freerdp_settings_get_bool((*context).settings, FreeRDP_SupportMultitransport),
                0
            );
            assert_eq!(
                freerdp_settings_get_uint32((*context).settings, FreeRDP_MultitransportFlags),
                0
            );
            assert!(find(other).is_some());
            assert_ne!(
                freerdp_settings_get_bool((*other).settings, FreeRDP_SupportMultitransport),
                0
            );
            for _ in 0..3 {
                let recovered = Session::recover_client(context, false).unwrap();
                {
                    let state = find(context).unwrap();
                    let hook = state.lock().unwrap();
                    assert!(
                        !hook.failed && !hook.migrated && !hook.sync_sent && !hook.sync_received
                    );
                    assert!(
                        hook.migrated_channels.is_empty()
                            && hook.request_id.is_none()
                            && hook.tunnel.is_none()
                    );
                    assert_eq!(hook.original.ReadPdu.unwrap() as usize, original_read);
                    assert_eq!(hook.send as usize, original_send);
                }
                assert_eq!(
                    freerdp_settings_get_uint32((*context).settings, FreeRDP_MultitransportFlags),
                    0x201
                );
                drop(recovered);
            }
            drop(unaffected);
            freerdp_client_context_free(context);
            freerdp_client_context_free(other);
        }
    }
    #[test]
    fn reused_dynamic_channel_ids_follow_the_new_create_transport() {
        let mut channels = HashSet::new();
        assert!(observe_route(&mut channels, b"\x10\x09unsupported\0", true));
        assert!(channels.contains(&9));
        assert!(observe_route(
            &mut channels,
            b"\x10\x09Microsoft::Windows::RDS::DisplayControl\0",
            false
        ));
        assert!(!channels.contains(&9));
        assert!(observe_route(
            &mut channels,
            b"\x10\x09Microsoft::Windows::RDS::DisplayControl\0",
            true
        ));
        assert!(channels.contains(&9));
        assert!(observe_route(&mut channels, b"\x30\x09data", false));
        assert!(channels.contains(&9));
    }
    #[test]
    fn migration_lists_are_bounded_and_support_multiple_dynamic_channels() {
        let bytes = [
            0x80, 0, 22, 0, 0, 0, 3, 0, 1, 0, 1, 0, 0, 0, 2, 0, 7, 0, 0, 0, 9, 0, 0, 0,
        ];
        assert_eq!(soft_sync(&bytes), Some(HashSet::from([7, 9])));
        for end in 0..bytes.len() {
            assert!(soft_sync(&bytes[..end]).is_none());
        }
        let mut lossy = bytes;
        lossy[10] = 3;
        assert!(soft_sync(&lossy).is_none());
        assert_eq!(
            soft_sync(&[0x80, 0, 8, 0, 0, 0, 1, 0, 0, 0]),
            Some(HashSet::new())
        );
    }
    #[test]
    fn transport_reply_cannot_modify_unrelated_channel_packets() {
        let mut bytes = vec![
            3, 0, 0, 27, 2, 0xf0, 0x80, 0x64, 0, 1, 3, 0xef, 0x70, 0x80, 12, 4, 0, 0, 0,
        ];
        bytes.extend_from_slice(&27u32.to_le_bytes());
        bytes.extend_from_slice(&0x80004004u32.to_le_bytes());
        assert_eq!(response(&bytes, Some(1007), Some(27)), Some(23));
        assert!(response(&bytes, Some(1008), Some(27)).is_none());
        assert!(response(&bytes, Some(1007), Some(28)).is_none());
        for length in 0..bytes.len() {
            assert!(response(&bytes[..length], Some(1007), Some(27)).is_none());
        }
        let mut channel_data = bytes.clone();
        channel_data[10..12].copy_from_slice(&1008u16.to_be_bytes());
        assert!(response(&channel_data, Some(1007), Some(27)).is_none());
        bytes.push(0);
        assert!(response(&bytes, Some(1007), Some(27)).is_none());
    }
}
