//! Per-account audio through system PulseAudio/PipeWire and standard RDP channels.
use crate::{json::J, rdp::abi::*};
use std::{
    ffi::c_void,
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::fd::AsRawFd,
    os::unix::{fs::OpenOptionsExt, process::ExitStatusExt},
    path::PathBuf,
    process::{Child, Command, Stdio},
    ptr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    time::Instant,
};
pub(super) mod local;
mod hardware_mixer;
mod native;
pub(crate) mod physical;
mod recovery;
pub(crate) mod routes;
mod silence;
pub use recovery::recover;

fn endpoint_properties(output: bool, label: &str) -> String {
    let quote = |value: &str| format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""));
    // These endpoints represent devices on the client, not software-only
    // sources. PipeWire otherwise marks pipe sources/null sinks as virtual,
    // causing desktop device selectors (including Plasma's tray) to hide them.
    let properties = quote(&format!(
        "device.description={} device.class=sound node.network=true node.virtual=false",
        quote(label)
    ));
    format!(
        "{}_properties={properties}",
        if output { "sink" } else { "source" }
    )
}
unsafe extern "C" {
    fn rdpsnd_server_context_new(vcm: *mut c_void) -> *mut HostSound;
    fn rdpsnd_server_context_free(context: *mut HostSound);
    fn rdpsnd_server_handle_messages(context: *mut HostSound) -> u32;
    fn audin_server_context_new(vcm: *mut c_void) -> *mut HostMicrophone;
    fn audin_server_context_free(context: *mut HostMicrophone);
    fn audin_server_set_formats(
        context: *mut HostMicrophone,
        count: isize,
        formats: *const HostAudioFormat,
    ) -> i32;
    fn calloc(count: usize, size: usize) -> *mut c_void;
    fn fcntl(fd: i32, command: i32, ...) -> i32;
}
fn format() -> HostAudioFormat {
    let mut f: HostAudioFormat = unsafe { std::mem::zeroed() };
    f.wFormatTag = 1;
    f.nChannels = 2;
    f.nSamplesPerSec = 44100;
    f.nAvgBytesPerSec = 176400;
    f.nBlockAlign = 4;
    f.wBitsPerSample = 16;
    f
}
fn pcm(f: &HostAudioFormat) -> bool {
    f.wFormatTag == 1
        && f.nChannels == 2
        && f.nSamplesPerSec == 44100
        && f.wBitsPerSample == 16
        && f.nBlockAlign == 4
        && f.cbSize == 0
}
struct Signals {
    sound: AtomicBool,
    microphone: AtomicBool,
    input: SyncSender<Vec<u8>>,
}
unsafe extern "C" fn activated(c: *mut HostSound) {
    if c.is_null() || (*c).client_formats.is_null() {
        return;
    }
    let signals = &*(*c).data.cast::<Signals>();
    for i in 0..(*c).num_client_formats.min(256) {
        if pcm(&*(*c).client_formats.add(i as usize)) {
            if (*c).SelectFormat.is_some_and(|select| select(c, i) == 0) {
                signals.sound.store(true, Ordering::Release);
            }
            break;
        }
    }
}
unsafe extern "C" fn microphone_open(c: *mut HostMicrophone, reply: *const HostAudioReply) -> u32 {
    if !c.is_null() && !reply.is_null() {
        (&*(*c).userdata.cast::<Signals>())
            .microphone
            .store((*reply).Result == 0, Ordering::Release);
    }
    0
}
unsafe extern "C" fn microphone_data(c: *mut HostMicrophone, data: *const HostAudioData) -> u32 {
    if c.is_null() || data.is_null() || (*data).Data.is_null() {
        return 0;
    }
    let stream = &*(*data).Data;
    let offset = (stream.pointer as usize).wrapping_sub(stream.buffer as usize);
    let length = stream.length.saturating_sub(offset);
    if offset > stream.length || length > 65536 || length % 4 != 0 || stream.pointer.is_null() {
        return 13;
    }
    let signals = &*(*c).userdata.cast::<Signals>();
    let _ = signals
        .input
        .try_send(std::slice::from_raw_parts(stream.pointer, length).to_vec());
    0
}
fn pulse(args: &[&str]) -> Result<String, String> {
    // The server can stay running while stream/control requests stop replying.
    // Neither teardown nor physical handoff may wait indefinitely for pactl.
    let out = Command::new("/usr/bin/timeout")
        .args(["--signal=KILL", "2", "/usr/bin/pactl"])
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().into())
    } else if matches!(out.status.code(), Some(124 | 137)) || out.status.signal() == Some(9) {
        Err("The audio server request timed out".into())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().into())
    }
}
fn move_streams(kind: &str, from: &str, to: &str) {
    let device_kind = if kind == "sink-inputs" {
        "sinks"
    } else {
        "sources"
    };
    let key = if kind == "sink-inputs" {
        "sink"
    } else {
        "source"
    };
    let Some(devices) = pulse(&["--format=json", "list", device_kind])
        .ok()
        .and_then(|s| J::parse(s.as_bytes()).ok())
    else {
        return;
    };
    let Some(index) = devices
        .arr()
        .iter()
        .find(|d| d["name"].str() == from)
        .map(|d| d["index"].int())
    else {
        return;
    };
    let Some(streams) = pulse(&["--format=json", "list", kind])
        .ok()
        .and_then(|s| J::parse(s.as_bytes()).ok())
    else {
        return;
    };
    for stream in streams.arr() {
        if stream[key].int() == index
            && stream["properties"]["application.name"].str() != "FNRDP"
            && stream["owner_module"] == J::Null
        {
            let _ = pulse(&[
                if kind == "sink-inputs" {
                    "move-sink-input"
                } else {
                    "move-source-output"
                },
                &stream["index"].int().to_string(),
                to,
            ]);
        }
    }
}
struct Devices {
    modules: Vec<String>,
    output: bool,
    name: String,
    previous: String,
    fifo: Option<PathBuf>,
}
impl Devices {
    fn new(output: bool) -> Result<Self, String> {
        let suffix = if output { "output" } else { "input" };
        let name = format!("fnrdp_{}_{}", std::process::id(), suffix);
        let mut d = Self {
            modules: Vec::new(),
            output,
            name,
            fifo: None,
            previous: pulse(&[if output {
                "get-default-sink"
            } else {
                "get-default-source"
            }])?,
        };
        let other = pulse(&[if output {
            "get-default-source"
        } else {
            "get-default-sink"
        }])
        .ok();
        if output {
            d.modules.push(pulse(&[
                "load-module",
                "module-null-sink",
                &format!("sink_name={}", d.name),
                "rate=44100",
                "channels=2",
                "format=s16le",
                &endpoint_properties(true, "Remote Desktop"),
            ])?);
        } else {
            let runtime = std::env::var_os("FNRDP_HOST_RUNTIME")
                .ok_or("Missing private microphone runtime")?;
            let fifo =
                PathBuf::from(runtime).join(format!("audio-input-{}.pipe", std::process::id()));
            d.modules.push(pulse(&[
                "load-module",
                "module-pipe-source",
                &format!("source_name={}", d.name),
                &format!("file={}", fifo.display()),
                "rate=44100",
                "channels=2",
                "format=s16le",
                &endpoint_properties(false, "Remote Desktop Microphone"),
            ])?);
            d.fifo = Some(fifo);
        }
        // Creating the playback monitor can change the source selected by
        // WirePlumber. Microphone creation never creates or selects a sink.
        if let Some(previous) = other.filter(|_| output) {
            let _ = pulse(&[
                if output {
                    "set-default-source"
                } else {
                    "set-default-sink"
                },
                &previous,
            ]);
        }
        recovery::save(&d)?;
        pulse(&[
            if output {
                "set-default-sink"
            } else {
                "set-default-source"
            },
            &d.name,
        ])?;
        move_streams(
            if output {
                "sink-inputs"
            } else {
                "source-outputs"
            },
            &d.previous,
            &d.name,
        );
        Ok(d)
    }
}
impl Drop for Devices {
    fn drop(&mut self) {
        if self.output {
            routes::remember_remote_streams(std::slice::from_ref(&self.name));
        }
        let current = pulse(&[if self.output {
            "get-default-sink"
        } else {
            "get-default-source"
        }]);
        if current.is_ok_and(|s| s == self.name) {
            let _ = pulse(&[
                if self.output {
                    "set-default-sink"
                } else {
                    "set-default-source"
                },
                &self.previous,
            ]);
        }
        move_streams(
            if self.output {
                "sink-inputs"
            } else {
                "source-outputs"
            },
            &self.name,
            &self.previous,
        );
        for id in self.modules.iter().rev() {
            recovery::unload_owned(id, &self.name);
        }
        if let Some(path) = &self.fifo {
            let _ = std::fs::remove_file(path);
        }
        recovery::forget(self);
    }
}
struct Pipe {
    child: Option<Child>,
    input: Option<File>,
    _devices: Devices,
}
impl Pipe {
    fn start(output: bool) -> Result<Self, String> {
        let devices = Devices::new(output)?;
        if !output {
            let input = OpenOptions::new()
                .write(true)
                .custom_flags(0x800 | 0x20000)
                .open(devices.fifo.as_ref().ok_or("Missing microphone pipe")?)
                .map_err(|e| e.to_string())?;
            return Ok(Self {
                child: None,
                input: Some(input),
                _devices: devices,
            });
        }
        let device = format!("{}.monitor", devices.name);
        let mut child = Command::new("/usr/bin/parec")
            .args([
                "--raw",
                "--format=s16le",
                "--rate=44100",
                "--channels=2",
                "--latency-msec=40",
                "--client-name=FNRDP",
                &format!("--device={device}"),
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
            return Err("Cannot create nonblocking audio pipe".into());
        }
        Ok(Self {
            child: Some(child),
            input: None,
            _devices: devices,
        })
    }
}
impl Drop for Pipe {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
pub struct Channel {
    native: Option<native::Native>,
    native_selected: bool,
    sound: *mut HostSound,
    microphone: *mut HostMicrophone,
    signals: Box<Signals>,
    input: Receiver<Vec<u8>>,
    output_pipe: Option<Pipe>,
    input_pipe: Option<Pipe>,
    output_buffer: Vec<u8>,
    output_silence: silence::Silence,
    input_buffer: Vec<u8>,
    start: Instant,
    sound_open: bool,
    output_attempted: bool,
    input_attempted: bool,
    microphone_attempted: bool,
    output_bytes: u64,
    input_bytes: u64,
}
impl Channel {
    pub unsafe fn new(vcm: *mut c_void, context: *mut Context) -> Result<Self, String> {
        recover()?;
        let playback = freerdp_settings_get_bool((*context).settings, FreeRDP_AudioPlayback) != 0
            && freerdp_settings_get_bool((*context).settings, FreeRDP_RemoteConsoleAudio) == 0;
        let (tx, rx) = mpsc::sync_channel(16);
        let mut c = Self {
            native: native::Native::new(vcm, playback),
            native_selected: false,
            sound: rdpsnd_server_context_new(vcm),
            microphone: audin_server_context_new(vcm),
            signals: Box::new(Signals {
                sound: AtomicBool::new(false),
                microphone: AtomicBool::new(false),
                input: tx,
            }),
            input: rx,
            output_pipe: None,
            input_pipe: None,
            output_buffer: Vec::new(),
            output_silence: silence::Silence::default(),
            input_buffer: Vec::new(),
            start: Instant::now(),
            sound_open: false,
            output_attempted: false,
            input_attempted: false,
            microphone_attempted: false,
            output_bytes: 0,
            input_bytes: 0,
        };
        if c.sound.is_null() || c.microphone.is_null() {
            return Err("Cannot allocate audio channels".into());
        }
        let f = calloc(1, std::mem::size_of::<HostAudioFormat>()).cast::<HostAudioFormat>();
        if f.is_null() {
            return Err("Cannot allocate audio format".into());
        }
        ptr::write(f, format());
        (*c.sound).server_formats = f;
        (*c.sound).num_server_formats = 1;
        (*c.sound).src_format = f;
        (*c.sound).latency = 40;
        (*c.sound).data = (&mut *c.signals as *mut Signals).cast();
        (*c.sound).rdpcontext = context;
        (*c.sound).Activated = Some(activated);
        (*c.microphone).userdata = (&mut *c.signals as *mut Signals).cast();
        (*c.microphone).rdpcontext = context;
        (*c.microphone).Data = Some(microphone_data);
        (*c.microphone).OpenReply = Some(microphone_open);
        if audin_server_set_formats(c.microphone, 1, f) == 0 {
            return Err("Cannot configure microphone format".into());
        }
        // A client can disable playback. Failure to open that optional channel
        // must not stop desktop, clipboard, or microphone negotiation.
        c.sound_open = playback
            && (*c.sound)
                .Initialize
                .is_some_and(|init| init(c.sound, 0) == 0);
        if !c.sound_open {
            eprintln!("Client did not enable audio playback");
        }
        Ok(c)
    }
    pub unsafe fn poll(&mut self, dynamic_ready: bool) {
        if self.sound_open {
            let _ = rdpsnd_server_handle_messages(self.sound);
        }
        if self.native.as_ref().is_some_and(native::Native::active) {
            if !self.native_selected {
                self.native_selected = true;
                self.input_pipe.take();
                self.output_pipe.take();
                if self.microphone_attempted {
                    if let Some(close) = (*self.microphone).Close {
                        close(self.microphone);
                    }
                }
                eprintln!("Using named native audio devices");
            }
            return;
        }
        if self.native.as_ref().is_some_and(native::Native::pending) {
            return;
        }
        if dynamic_ready && !self.microphone_attempted {
            self.microphone_attempted = true;
            if (*self.microphone)
                .Open
                .is_none_or(|open| open(self.microphone) == 0)
            {
                eprintln!("Client did not enable microphone redirection");
            }
        }
        if self.signals.sound.load(Ordering::Acquire) && !self.output_attempted {
            self.output_attempted = true;
            match Pipe::start(true) {
                Ok(p) => {
                    self.output_pipe = Some(p);
                    eprintln!("Audio playback ready: PCM 44100 Hz stereo");
                }
                Err(e) => eprintln!("Audio playback unavailable: {e}"),
            }
        }
        if self.signals.microphone.load(Ordering::Acquire) && !self.input_attempted {
            self.input_attempted = true;
            match Pipe::start(false) {
                Ok(p) => {
                    self.input_pipe = Some(p);
                    eprintln!("Remote microphone ready: PCM 44100 Hz stereo");
                }
                Err(e) => eprintln!("Microphone unavailable: {e}"),
            }
        }
        if let Some(p) = &mut self.output_pipe {
            let mut bytes = [0; 16384];
            for _ in 0..16 {
                match p
                    .child
                    .as_mut()
                    .unwrap()
                    .stdout
                    .as_mut()
                    .unwrap()
                    .read(&mut bytes)
                {
                    Ok(n) if n > 0 => self.output_buffer.extend_from_slice(&bytes[..n]),
                    _ => break,
                }
            }
            let consumed = self.output_buffer.len() / 4 * 4;
            let n = self.output_silence.prefix(&self.output_buffer[..consumed]);
            if n > 0 {
                let timestamp = self.start.elapsed().as_millis() as u32;
                // The selected wire format is already exactly the captured
                // PCM format, so modern clients need no codec conversion.
                let sent = if (*self.sound).clientVersion >= 8 {
                    (*self.sound).SendSamples2.is_some_and(|send| {
                        send(
                            self.sound,
                            (*self.sound).selected_client_format,
                            self.output_buffer.as_ptr().cast(),
                            n,
                            timestamp as u16,
                            timestamp,
                        ) == 0
                    })
                } else {
                    (*self.sound).SendSamples.is_some_and(|send| {
                        send(
                            self.sound,
                            self.output_buffer.as_ptr().cast(),
                            n / 4,
                            timestamp as u16,
                        ) == 0
                    })
                };
                if sent {
                    self.output_bytes += n as u64;
                }
            }
            self.output_buffer.drain(..consumed);
        }
        while let Ok(bytes) = self.input.try_recv() {
            if self.input_buffer.len() + bytes.len() <= 65536 {
                self.input_buffer.extend(bytes);
            }
        }
        if let Some(p) = &mut self.input_pipe {
            if let Ok(n) = p.input.as_mut().unwrap().write(&self.input_buffer) {
                self.input_bytes += n as u64;
                self.input_buffer.drain(..n);
            }
        } else {
            self.input_buffer.clear();
        }
    }
}
impl Drop for Channel {
    fn drop(&mut self) {
        self.native.take();
        unsafe {
            if !self.microphone.is_null() {
                if let Some(close) = (*self.microphone).Close {
                    close(self.microphone);
                }
                audin_server_context_free(self.microphone);
            }
            if !self.sound.is_null() {
                if let Some(stop) = (*self.sound).Stop {
                    stop(self.sound);
                }
                rdpsnd_server_context_free(self.sound);
            }
            eprintln!(
                "Audio session ended: playback {} PCM bytes, microphone {} PCM bytes",
                self.output_bytes, self.input_bytes
            );
        }
    }
}
