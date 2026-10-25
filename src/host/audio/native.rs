//! Device inventory and PCM streams scoped to the authenticated user's sound server.
use super::*;
use crate::microphone::{self as wire, Device};
use std::{
    collections::BTreeMap,
    sync::Arc,
    thread::{self, JoinHandle},
    time::Duration,
};
unsafe extern "C" {
    fn WTSVirtualChannelOpen(
        server: *mut c_void,
        session: u32,
        name: *const std::ffi::c_char,
    ) -> *mut c_void;
    fn WTSVirtualChannelClose(channel: *mut c_void) -> i32;
    fn WTSVirtualChannelRead(
        channel: *mut c_void,
        timeout: u32,
        buffer: *mut u8,
        size: u32,
        read: *mut u32,
    ) -> i32;
    fn WTSVirtualChannelWrite(
        channel: *mut c_void,
        buffer: *const u8,
        size: u32,
        written: *mut u32,
    ) -> i32;
}
pub struct Native {
    active: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    start: Instant,
}
impl Native {
    pub unsafe fn new(vcm: *mut c_void, playback: bool) -> Option<Self> {
        let channel = WTSVirtualChannelOpen(vcm, u32::MAX, c"fnrdpau".as_ptr()) as usize;
        eprintln!("Native audio endpoint channel offered: {}", channel != 0);
        if channel == 0 {
            return None;
        }
        let active = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let a = active.clone();
        let s = stop.clone();
        let worker = thread::spawn(move || {
            if let Err(e) = run(channel, &a, &s, playback) {
                eprintln!("Native audio unavailable: {e}");
            }
            a.store(false, Ordering::Release);
            unsafe {
                WTSVirtualChannelClose(channel as _);
            }
        });
        Some(Self {
            active,
            stop,
            worker: Some(worker),
            start: Instant::now(),
        })
    }
    pub fn active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }
    pub fn pending(&self) -> bool {
        !self.stop.load(Ordering::Acquire) && self.start.elapsed() < Duration::from_secs(3)
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}
fn send(channel: usize, kind: u8, id: u32, body: &[u8]) -> Result<(), String> {
    let b = wire::packet(kind, id, body);
    let mut n = 0;
    if b.len() > wire::MAX_PACKET
        || unsafe { WTSVirtualChannelWrite(channel as _, b.as_ptr(), b.len() as u32, &mut n) } == 0
        || n != b.len() as u32
    {
        return Err("Audio channel write failed".into());
    }
    Ok(())
}
struct Endpoint {
    device: Device,
    name: String,
    module: String,
    fifo: Option<PathBuf>,
    input: Option<File>,
    capture: Option<Child>,
    buffer: Vec<u8>,
    output_silence: silence::Silence,
    active: bool,
}
impl Endpoint {
    fn start_capture(&mut self) -> Result<(), String> {
        self.output_silence = silence::Silence::default();
        let mut child = Command::new("/usr/bin/parec")
            .args([
                "--raw",
                "--format=s16le",
                "--rate=44100",
                "--channels=2",
                "--latency-msec=40",
                "--client-name=FNRDP",
                &format!("--device={}.monitor", self.name),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let fd = child.stdout.as_ref().unwrap().as_raw_fd();
        if unsafe { fcntl(fd, 4, fcntl(fd, 3, 0) | 0x800) } < 0 {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Cannot open speaker capture".into());
        }
        self.capture = Some(child);
        Ok(())
    }
    fn new(device: Device) -> Result<Self, String> {
        let kind = if device.output { "spk" } else { "mic" };
        let name = format!("fnrdp_{}_{kind}_{}", std::process::id(), device.id);
        let mut e = Self {
            device,
            name,
            module: String::new(),
            fifo: None,
            input: None,
            capture: None,
            buffer: vec![],
            output_silence: silence::Silence::default(),
            active: false,
        };
        let properties = super::endpoint_properties(e.device.output, &e.device.label);
        if e.device.output {
            e.module = pulse(&[
                "load-module",
                "module-null-sink",
                &format!("sink_name={}", e.name),
                &properties,
                "rate=44100",
                "channels=2",
                "format=s16le",
            ])?;
            // Keep the speaker monitor ready before the first sound. Waiting
            // for periodic app queries loses its opening samples and blocks
            // the PCM worker. Exact-silence suppression keeps idle capture
            // off the network without restarting the client's playback clock.
            e.start_capture()?;
        } else {
            let runtime =
                std::env::var_os("FNRDP_HOST_RUNTIME").ok_or("Missing private audio runtime")?;
            let fifo = PathBuf::from(runtime).join(format!(
                "audio-mic-{}-{}.pipe",
                std::process::id(),
                e.device.id
            ));
            e.module = pulse(&[
                "load-module",
                "module-pipe-source",
                &format!("source_name={}", e.name),
                &properties,
                &format!("file={}", fifo.display()),
                "rate=44100",
                "channels=2",
                "format=s16le",
            ])?;
            e.fifo = Some(fifo);
            e.input = Some(
                OpenOptions::new()
                    .write(true)
                    .custom_flags(0x800 | 0x20000)
                    .open(e.fifo.as_ref().unwrap())
                    .map_err(|e| e.to_string())?,
            );
        }
        Ok(e)
    }
}
impl Drop for Endpoint {
    fn drop(&mut self) {
        if let Some(c) = &mut self.capture {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.input.take();
        if !self.module.is_empty() {
            recovery::unload_owned(&self.module, &self.name);
        }
        if let Some(p) = &self.fifo {
            let _ = std::fs::remove_file(p);
        }
    }
}
struct Inventory {
    endpoints: BTreeMap<u32, Endpoint>,
    previous: [String; 2],
    selected: [String; 2],
}
impl Inventory {
    fn new() -> Self {
        Self {
            endpoints: BTreeMap::new(),
            previous: [
                pulse(&["get-default-source"]).unwrap_or_default(),
                pulse(&["get-default-sink"]).unwrap_or_default(),
            ],
            selected: Default::default(),
        }
    }
    fn update(&mut self, devices: Vec<Device>) -> Result<(), String> {
        // Prepare additions before replacing the inventory, so failure preserves working devices.
        let mut additions = Vec::new();
        for d in &devices {
            if !self
                .endpoints
                .get(&d.id)
                .is_some_and(|e| e.device.label == d.label && e.device.output == d.output)
            {
                additions.push((d.id, Endpoint::new(d.clone())?));
            }
        }
        for (id, e) in additions {
            self.endpoints.insert(id, e);
        }
        for output in [false, true] {
            let index = output as usize;
            let key = if output {
                "get-default-sink"
            } else {
                "get-default-source"
            };
            let current = pulse(&[key]).unwrap_or_default();
            let removed_current = self
                .endpoints
                .values()
                .any(|e| e.name == current && !devices.iter().any(|d| d.id == e.device.id));
            if self.selected[index].is_empty() || current == self.selected[index] || removed_current
            {
                if let Some(d) = devices
                    .iter()
                    .find(|d| d.output == output && d.default)
                    .or_else(|| devices.iter().find(|d| d.output == output))
                {
                    let name = &self.endpoints[&d.id].name;
                    recovery::save_default(output, name, &self.previous[index])?;
                    pulse(&[
                        if output {
                            "set-default-sink"
                        } else {
                            "set-default-source"
                        },
                        name,
                    ])?;
                    if self.selected[index].is_empty() || removed_current {
                        move_streams(
                            if output {
                                "sink-inputs"
                            } else {
                                "source-outputs"
                            },
                            if removed_current {
                                &current
                            } else {
                                &self.previous[index]
                            },
                            name,
                        );
                    }
                    self.selected[index] = name.clone();
                } else if removed_current {
                    let _ = pulse(&[
                        if output {
                            "set-default-sink"
                        } else {
                            "set-default-source"
                        },
                        &self.previous[index],
                    ]);
                    self.selected[index].clear();
                }
            }
        }
        self.endpoints
            .retain(|id, _| devices.iter().any(|d| d.id == *id));
        eprintln!(
            "Native audio devices: {} speakers, {} microphones",
            devices.iter().filter(|d| d.output).count(),
            devices.iter().filter(|d| !d.output).count()
        );
        Ok(())
    }
}
impl Drop for Inventory {
    fn drop(&mut self) {
        super::routes::remember_remote_streams(
            &self
                .endpoints
                .values()
                .filter(|endpoint| endpoint.device.output)
                .map(|endpoint| endpoint.name.clone())
                .collect::<Vec<_>>(),
        );
        for output in [false, true] {
            let current = pulse(&[if output {
                "get-default-sink"
            } else {
                "get-default-source"
            }])
            .unwrap_or_default();
            if self.endpoints.values().any(|e| e.name == current) {
                let _ = pulse(&[
                    if output {
                        "set-default-sink"
                    } else {
                        "set-default-source"
                    },
                    &self.previous[output as usize],
                ]);
            }
            for e in self
                .endpoints
                .values()
                .filter(|e| e.device.output == output)
            {
                move_streams(
                    if output {
                        "sink-inputs"
                    } else {
                        "source-outputs"
                    },
                    &e.name,
                    &self.previous[output as usize],
                );
            }
        }
    }
}
fn run(
    channel: usize,
    active: &AtomicBool,
    stop: &AtomicBool,
    playback: bool,
) -> Result<(), String> {
    let mut devices = Inventory::new();
    send(channel, wire::HELLO, 0, &[])?;
    let mut at = Instant::now() - Duration::from_secs(2);
    while !stop.load(Ordering::Acquire) {
        for _ in 0..64 {
            let mut n = 0;
            if unsafe { WTSVirtualChannelRead(channel as _, 0, ptr::null_mut(), 0, &mut n) } == 0
                || n == 0
            {
                break;
            }
            if n as usize > wire::MAX_PACKET {
                return Err("Oversized native audio packet".into());
            }
            let mut b = vec![0; n as usize];
            if unsafe { WTSVirtualChannelRead(channel as _, 0, b.as_mut_ptr(), n, &mut n) } == 0 {
                return Err("Audio channel read failed".into());
            }
            b.truncate(n as usize);
            let Some((kind, id, body)) = wire::parse(&b) else {
                return Err("Invalid native audio packet".into());
            };
            match kind {
                wire::INVENTORY => {
                    let mut inventory = wire::inventory(body)?;
                    inventory.retain(|device| !device.output || playback);
                    devices.update(inventory)?;
                    send(channel, wire::READY, 0, &[])?;
                    active.store(true, Ordering::Release);
                }
                wire::PCM if active.load(Ordering::Acquire) && body.len() % 4 == 0 => {
                    if let Some(e) = devices.endpoints.get_mut(&id).filter(|e| !e.device.output) {
                        if e.buffer.len() + body.len() <= 65536 {
                            e.buffer.extend_from_slice(body);
                        }
                    }
                }
                _ => {}
            }
        }
        if active.load(Ordering::Acquire)
            && at.elapsed() >= Duration::from_millis(500)
            && devices.endpoints.values().any(|e| !e.device.output)
        {
            at = Instant::now();
            // Microphone capture still requires an application recording it.
            // Speaker playback never needs app enumeration to deliver PCM.
            let rows = pulse(&["--format=json", "list", "source-outputs"])
                .ok()
                .and_then(|s| J::parse(s.as_bytes()).ok());
            let sources = pulse(&["--format=json", "list", "sources"])
                .ok()
                .and_then(|s| J::parse(s.as_bytes()).ok());
            if let (Some(rows), Some(sources)) = (rows, sources) {
                for e in devices.endpoints.values_mut().filter(|e| !e.device.output) {
                    let used = sources
                        .arr()
                        .iter()
                        .find(|s| s["name"].str() == e.name)
                        .is_some_and(|s| {
                            rows.arr().iter().any(|r| {
                                r["source"].int() == s["index"].int() && !r["corked"].bool()
                            })
                        });
                    if used != e.active {
                        send(channel, wire::ACTIVE, e.device.id, &[used as u8])?;
                        e.active = used;
                        if !used {
                            e.buffer.clear();
                        }
                    }
                }
            }
        }
        let mut bytes = [0; 8192];
        for e in devices.endpoints.values_mut() {
            if let Some(input) = &mut e.input {
                if let Ok(n) = input.write(&e.buffer) {
                    e.buffer.drain(..n);
                }
            }
            if let Some(capture) = &mut e.capture {
                for _ in 0..8 {
                    match capture.stdout.as_mut().unwrap().read(&mut bytes) {
                        Ok(n) if n > 0 => {
                            e.buffer.extend_from_slice(&bytes[..n]);
                            let consumed = e.buffer.len() / 4 * 4;
                            let n = e.output_silence.prefix(&e.buffer[..consumed]);
                            if n > 0 {
                                send(channel, wire::PCM, e.device.id, &e.buffer[..n])?;
                            }
                            // Keep the device/player alive and its latency
                            // policy intact. Discard only transmitted samples
                            // and suppressed exact silence, never queue idle
                            // audio to be played when sound resumes.
                            e.buffer.drain(..consumed);
                        }
                        _ => break,
                    }
                }
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}
