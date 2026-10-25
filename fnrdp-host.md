# FNRDP Host test report - 2026-10-18

Current development version is **2026.10-6 (draft)**. Branch: **revision/2026.10-6**. This is an experimental host with working client interoperability, not yet a complete KRDP replacement. Earlier results below were recorded with 2026.10-2; the printer/filesystem retest is described separately.

## Exact desktop graphics and reusable regions - 2026-10-25

Standard RDPGFX sessions now send suitable desktop regions losslessly and retain
them in the client's standard bitmap cache. Returning to the same content uses
SurfaceToCache/CacheToSurface operations instead of another lossy video picture.
This removes persistent compression noise from flat backgrounds, borders and
text together. Cache entries contain only pixels painted exactly, compare their
full contents after hash lookup, belong to one connection and use at most
768 slots / 12 MiB. The source comparison is bounded to 16 million pixels;
larger layouts retain their existing video path.

Photographs and sustained motion retain the predictive video encoder. After
motion stops, one bounded settling pass restores suitable UI regions exactly.
The classifier rejects blurred photographs and small noisy animations; it does
not repeatedly send unchanged idle images. A resize/recovery recreates the
surface state, and bitmap changes invalidate the tiled encoder's source-image
comparison before video resumes. Native FNRDP graphics bypasses this mechanism.
No audio, capture-rate, video-quality or transport-buffer policy changed.

Windows 10's actual mstsc client received the same 1280 x 768 test pages from
the unchanged fa13d4a host and the candidate, with audio disabled in both runs.
Measurements below count host-to-client Ethernet bytes on the test link,
including transport headers, rather than encoded payload alone. The 60-second
sequence included tab changes, numeric/row updates, photographs and a gradient.

| Measurement | Previous host | Candidate |
| --- | ---: | ---: |
| Mixed sequence, total | 876,966 bytes | 502,023 bytes |
| Mixed sequence, average | 14.62 KB/s | 8.37 KB/s |
| Repeat return to the table | 129,174 bytes | 13,374 bytes |
| First new-tab page | 43,547 bytes | 48,881 bytes |
| First changed table rows | 5,102 bytes | 24,436 bytes |
| Return from those rows | 4,647 bytes | 776 bytes |
| First photograph transition | 57,095 bytes | 184,987 bytes |
| First gradient | 22,559 bytes | 97,392 bytes |

KB is decimal. The mixed sequence used 43% fewer bytes and the repeated table
return used 90% fewer. First-use exact updates can cost more, and predictive
video history differs when intervening UI frames no longer enter the encoder.
These results establish savings for this workload, not lower traffic for every
page or parity with a matched Windows host. Detailed photographs remain lossy.

The settled table received by mstsc matched every source RGB pixel, including
after photo/video transitions. The previous host's final table had a mean
absolute channel error of 3.09 and only 3.39% exact pixels. An emulated 150 ms
RTT / 10 Mbit/s path and 160 rapid control changes recovered to the exact image
without disconnection or codec fallback. The warmed-cache latency run is kept
separately and is not used for the cold-cache improvement percentage.

A standard FreeRDP client passed live resizing and two 750 x 850 output surfaces.
The visible fixture on both outputs matched exactly after cached restoration;
the native taskbar overlay was excluded. The harness used KWin's normal move to
next screen action because Qt initially placed both fullscreen test windows on
the first output. Native FNRDP H.264 software decoding stayed connected through
60 telemetry samples, with a median 58.96 decoded fps during the 48 moving
samples. A simultaneous 60-second, four-tone redirected-audio clip delivered
14.98 / 14.98 / 14.98 / 14.96 seconds per section, with a maximum 20 ms detector
gap. This does not measure physical display latency or subjective A/V sync.

Screenshots, packet headers, recordings and detailed results are outside the
repository. This initial pass did not cover Harry's actual VPN, Windows 11/macOS
clients, physical GPU encoders or physical gaming feel. The follow-up below adds
Windows 11 and macOS coverage; real VPN and hardware gaming remain separate.

## Mixed video and desktop color follow-up - 2026-10-25

Windows App on macOS exposed two additional transitions: video could skip pixels
that an exact bitmap had repainted, and the software encoder's color conversion
could disagree with the Mac decoder. System encoder history is now invalidated
after exact updates. The Mac compatibility path uses rounded full-range BT.601
samples with BT.709 primaries and an sRGB transfer function; other clients retain
their existing conversion. The public FFmpeg metadata filter changes headers
without re-encoding the pictures. The user confirmed consistent hover colors,
no noticeable delayed Konsole brightening, and good YouTube playback.

A moving preview previously repainted the whole surface through the lossy codec.
Video pictures remain complete for prediction and packed chroma, while their
destination metadata now limits repainting to changed desktop tiles. The real
AVC444 v1/v2 decoder test covers 24 changing preview frames per version and checks
every surrounding RGB pixel. A separate two-output decoder test keeps an
untouched output exact after bitmap invalidation, then resumes its retained
video history without repainting the other output. In live Windows 10, all 428,800 sampled surrounding
pixels stayed unchanged while the preview encoded at 57.8-58.8 fps. The Mac user
also confirmed that the surrounding buttons and colors look correct.

The latest matched 60-second workload used 413,253 host-to-client Ethernet bytes
(6.89 KB/s), compared with the original grain-report baseline's 876,966 bytes
(14.62 KB/s), about 53% less. Both TCP and UDP are included; the initial TCP-only
capture was discarded because graphics used encrypted UDP. The idle portion
sent 398 bytes over 10.005 seconds. The visible settled table matched the source
exactly across 448,000 RGB pixels, excluding client chrome, clipped areas and
the Windows activation overlay. These are controlled VM results, not Harry's
actual VPN or a Windows-to-Windows parity claim. Photographic video remains
lossy. A fresh native headless FNRDP session stayed connected for all 30 samples,
with median 59.95 decoded fps and zero queued updates. This pass does not measure
physical presentation or A/V synchronization and changes no audio settings.

Windows 11 stock mstsc then passed 12 forced video/static/hover cycles. All
3,072 sampled pixels in each of three settled captures matched the palette
exactly. Its active preview also left all 428,800 checked surrounding pixels
unchanged. TLS/PAM sign-in used the existing test account and the user personally
accepted the test host certificate warning.

## Host certificate maintenance - 2026-10-25

Manager startup and host enrollment check the built-in self-signed identity.
Healthy certificates remain byte-for-byte identical. New certificates last
3650 days, and certificates expiring within 30 days renew using the same key.
A missing certificate is regenerated from its existing key. Legacy RDP retains
its separate RSA 2048 key; ordinary TLS uses RSA 3072 for new identities.
Private temporary directories and files use modes 0700 and 0600. Publication is
atomic for a retained-key renewal, and a failed request preserves the old pair.

Disposable OpenSSL tests verify long validity, unchanged healthy identities,
same-key renewal, missing-certificate repair, permissions and failure cleanup.
Renewal changes the certificate fingerprint, so a client can request a new trust
decision. This does not bypass client validation, remove expiration from X.509,
or renew periodically during an indefinitely running manager process.

## Native playback selection after physical login - 2026-10-24

The old host reproduced a native-output recovery failure on the test VM. Before
Windows mstsc connected with Play on remote computer, loopback output 1 was the
native selection. After PLM took over, the native sinks had been recreated with
different names and playback fell back to output 0. The old teardown restored a
saved sink name before releasing its raw ALSA nodes, and did not retain the
native device identity or the application's original route. The exact reported
hardware symptom where toggling the selected device could not move Firefox was
not independently reproduced on the VM; ordinary VM output switching did work.

Before preparing an authenticated remote desktop, the host now journals the
native playback device, port and existing application routes in a private
`native-playback.json` under its per-account state directory. Hardware identity
includes the device bus/serial and PCM/profile rather than relying on a volatile
PipeWire sink name. Remote-device playback preferences remain separate. The
host records applications opened during physical RDP playback and releases its
raw ALSA helper nodes before attempting native restoration.

The existing bounded user audio-recovery helper restores the native selection
and affected application streams only after PLM owns that account's physical
seat and no RDP connection is active. It rechecks ownership before changing
routes. A pending recovery survives reboot. If the saved device name was already
restored but later became stale at boot, recovery checks the configured default;
a different subsequent user selection is preserved. Healthy audio needs no
PipeWire or browser restart. No encoding, decoding, PCM format, buffering or
latency policy changed, and no dependencies or new permanent services were added.

VM verification used native ALSA loopback outputs and simultaneous monitor
recordings, not just the default-device label. Active-session PLM takeover,
orderly mstsc disconnect, abrupt client exit, first RDP login after reboot, and
physical-only login after a separate reboot passed. The physical-only startup
had neither an active RDP session nor the previous `was-remote` runtime marker.
Firefox video progressed and audio was measured only on the selected output;
switching both ways and reopening the disposable browser also passed. A native
FNRDP-to-FNRDP redirected-playback test delivered the expected tone to its
negotiated client sink. The other test account's three audio-service PIDs were
unchanged during the live handoff tests before the reboot checks.

The full suite passed 314 unit tests and seven integration tests, strict
all-target Clippy, the release build and CTest without compiler warnings/errors.
Source-name recovery, different PCM devices, reused stream/process identities
and preservation of later user choices have focused Rust tests. Screenshots and
recordings are kept outside the repository. These VM results do not certify
shy-pc's specific USB headset, HDMI device or driver behavior; no physical
machines were used for this investigation.

An initial Windows-to-dev-VM connection failed before audio setup with the
dev compositor's output-configuration protocol mismatch. The audio host cases
therefore used the second VM; the dev VM supplied the current build and native
client. That separate display issue was not changed by this audio fix.

## Host restart and upgrade lifecycle - 2026-10-24

The 2026.10-6 worker handles SIGTERM/SIGINT as deliberate administrative
session endings. Each peer sends `ERRINFO_RPC_INITIATED_DISCONNECT` (1), then
closes and drains the RDP/TLS transport for at most two seconds. The worker
stops accepting connections and waits for its peer cleanup before exiting.
Intentional shutdown revokes reconnect grants; ordinary transport loss keeps
its existing recovery policy. The worker unit has `TimeoutStopSec=5`, so systemd
forcibly ends a stuck worker after five seconds. This limits connection shutdown;
the subsequent stop helper and service startup are separate systemd operations.

The public router is now a required, ordered dependency of discovery and account
workers. The privileged guard/seat dependency chain remains required, while
optional name discovery remains a `Wants` dependency. A packaging regression
checks that every installed helper can be reached through startup dependencies,
including the account drop-in; ordering or `PartOf` alone does not count.

VM checks: the normal Windows 10 mstsc client connected with automatic reconnect
enabled, authenticated and received a recovery cookie. Running the actual package
upgrade hook delivered a deliberate server disconnect, closed mstsc without its
retry counter, and restored discovery, router, seat, worker and guard services.
The complete hook took 2.785 seconds. No new connection attempt appeared in the
Windows event log during the following 90 seconds. A live FreeRDP client received
server reason 1. An isolated systemd fixture verified adoption of newly installed
helpers by an old active manager, independent worker startup, preservation of
stopped state and enablement, and a forced stop of a SIGTERM-ignoring process in
5.185 seconds including command overhead. A real NLA RDP client was then frozen
with SIGSTOP, preventing all reads and acknowledgments. Its worker stopped
successfully in 3.223 seconds while the client was still frozen; after SIGCONT,
the client received administrative reason 1. These checks used only the VMs.

The worker must be running this implementation to handle a stop gracefully;
installing a new executable cannot change the signal handler of an older process
already in memory. No graphics, audio buffering or channel policy changed here.

## Plasma desktop handoff fixes - 2026-10-22

The 2026.10-5 release fixed desktop icons disappearing when a second RDP monitor replaces existing Plasma views, and secondary taskbars losing their pinned launcher lists. The panel adapter preserves typed launcher/tray lists instead of importing comma-separated strings into a live StringList setting. Icons are re-registered after the bounded output/panel transition, with manual positioning suspended only during that refresh so Plasma does not reset their saved coordinates.

Native and RDP icon positions have separate per-account recovery snapshots. Physical return restores native resolution maps and sort preferences, while new files remain in the same desktop directory. Reconnecting restores RDP positions and Plasma's retained secondary-screen association. Native icon recovery runs as a bounded user helper and checks physical ownership before writing; it does not hold up PLM authentication. A stale saved activity is repaired before creating the remote desktop, without switching an existing valid activity.

On the Plasma 6.8.1 VM, repeated single/dual transitions, exact native/RDP position comparisons, a real drag onto the secondary screen, a cold connection before SSH, and authentication through the actual PLM console passed. All temporary observer widgets and files were removed. The candidate is installed only on the dev VM; broader deployment remains pending draft review. Rust tests and strict Clippy pass. [Detailed results and limits](artifacts/plasma-desktop-2026-10-22/results.json).

The optional observer under `tests/live/PlasmaDesktopProbe` is for explicitly installed VM diagnostics only. It reads live model/grid counts through the installed Plasma QML objects; remove both its widget and package after testing. It is not part of the application install.

## WAN frame flow and recovery - 2026-10-21

The later pause investigation found host capture stopping behind delayed native
ACKs, full H.264 keyframe bursts every two seconds, and repeated UDP congestion
cuts inside one round trip. Fast source-gap repair, redundant cumulative ACKs
on the existing TLS/TCP connection, bounded transit-tail credit, RTT-aware
congestion recovery and less frequent routine H.264 keyframes address those
software problems. Fresh encoder contexts still begin with keyframes.

A retained-build Acer-to-shy-pc 1080p AVC444v2 run delivered **56.94 updates/s**
over 155 settled seconds at median 134 ms ping, with GPU encoding/decoding and
no fallback. The original paired-capture baseline was 43.87 updates/s. These
are sequential runs on a variable WAN. Routine bursts are fixed; occasional
roughly 150 ms recovery pauses remain. **Constant 60 FPS and a completely
stutter-free WAN session are not established.**
[Traces, failed experiments, screenshot and final results](artifacts/wan-loss-recovery-2026-10-21/notes.md).

Fractional client refresh rates are now preserved when close to a standard mode.
Acer's virtual output applies 60.049 Hz instead of 60 Hz, matching its reported
60.05 Hz maximum in Connection information.
[Verification](artifacts/fractional-refresh-2026-10-21/notes.md).

At roughly 122-123 ms latency, Acer to shy-pc delivered **42.79 updates/s** in a
90-sample 1080p AVC444v2 animation run, versus **20.13 updates/s** with the old
three-update window. Rolling peaks approached 60 FPS; steady 60 is not proven.
The native window now adapts to transit/decode timing, with bounded jitter
allowance, queue backoff and byte limits. A four-second network interruption
recovered without reconnecting or leaving AVC444v2. Probe-based recovery avoids
mistaking a network pause for a decoder failure. Diagnostics name the active
codec, and the independent-streams suffix was removed from Connection information.

Real window dragging averaged 38.95 delivered updates/s. Twelve maximize/restore
transitions completed; windowed/fullscreen switching correctly resized between
1280x800 and 1920x1080. These checks do not establish flawless animation or
physical input latency. All four machines share the final client/host build;
205 library tests, strict Clippy and the release build pass.
[Measurements, screenshots and limitations](artifacts/adaptive-window-2026-10-21/notes.md).

## Single-monitor 1440p AVC444 investigation - 2026-10-21

Native encoding no longer blocks the peer's input/device loop while GPU workers
finish. A bounded completion event collects the output batch. Manual resolution
changes preserve the client display's refresh rate, and the native graphics
offer window starts when its channel is eligible instead of during desktop startup.
Frame-interval diagnostics now distinguish sustained motion from idle output.

On Acer HD 620 host to shy-pc client, one 2560x1440 AVC444 output delivered
about **44-46 fps** for continuous animation and **47.35 fps** during a verified
window-drag run. Input-loop send work fell from roughly 22 ms to 0.06 ms, but
full-screen throughput did not improve. Maximize/restore still has occasional
long gaps. A 169.831 Hz virtual display is negotiated correctly; that is a
capability, not a demonstrated delivered frame rate. Its animated test was slower.

An eight-second network interruption recovered automatically to hardware native
AVC444 and encrypted UDP. 200 Rust unit tests, two integration tests, strict
Clippy and the release build pass. All 22 packaged runtime files match across
shy-pc, Acer and both VMs. **Sustained 1440p60 and dual-output 60 fps remain
unfinished.** [Measurements and experiment caveats](artifacts/overnight-2026-10-21/notes.md)
record unsuccessful variants as well as the verified fixes.

## Graphics throughput and session sleep inhibition - 2026-10-19

The client now wakes as soon as decoded pixels are ready. Native frames move directly into session ownership and an implicitly shared QImage, removing the native GDI round-trip and Qt deep copy. The only C++ change is the existing Qt/Rust image ownership glue. Rust maps capture samples read-only, feeds independent output encoder caches directly, and recycles GPU readback buffers. Capture, encoder and decoder queues remain bounded; this is still not end-to-end zero-copy.

Native clients without AV1 hardware decoding can now negotiate **native full-color H.264** with system FFmpeg hardware decoding, using VA-API on Intel/AMD or CUDA/NVDEC on NVIDIA. This fixes the Acer's system FreeRDP build having FFmpeg hardware decoding disabled. AV1-capable clients retain AV1 priority. Old hosts and unmodified Microsoft clients retain standard RDPGFX/H.264 compatibility. Active GPU failure retains a bounded fresh-history CPU retry; native graphics failure retains standard H.264 recovery.

The reliable UDP window now uses its existing 128-datagram ACK history fully, rather than limiting a 20 ms connection to roughly 25 Mbit/s. A receive burst is bounded by **8 MiB and 8192 fragments**; the old 512-fragment bound could fail well below its intended byte allowance. Millisecond wait overshoot no longer accumulates into a lower frame-rate ceiling, and up to three native frames may be in flight only while decoding stays fast.

| Measurement/check | Result |
| --- | --- |
| Acer Intel HD 620, one 1920 x 1080 display, 60.05 Hz ceiling | Hardware H.264 reached **59.79 decoded fps**, 20.46 ms p95 frame gap. A final-build repeat measured **55.13 fps**, 20.79 ms p95. Both used encrypted UDP with no retransmitted datagrams. This is a measured range, not a guaranteed locked 60 fps. |
| Two-output AMD AV1 loopback, 2560 x 1440 + 1920 x 1080 | Corrected baseline **27.93 fps**, final **59.99 native updates/s**, 19.09 ms p95 primary frame gap. Busy input-to-decoded-pixel samples improved from 138-166 ms to 94-102 ms. Both outputs accepted input. |
| Secondary output cadence | FrameAnimation runs produced about 27-30 visible changes/s on the secondary output; a shared-clock fixture produced 51.26. Independent-window and shared-clock diagnostics are saved. These results do **not** establish two independently animated 60 fps displays or 170 fps. Continue investigating source/capture/presentation cadence next. |
| Same-packet dual-output AV1 decoding on AMD | CPU 21.026 ms vs GPU 7.800 ms; GPU output pixel-identical. |
| Same-packet dual-output H.264 decoding | Intel: CPU 47.629 ms vs GPU 23.851 ms. AMD: CPU 22.635 ms vs GPU 5.975 ms. Both output images match pixel-for-pixel. |
| GPU failure and native rejection | Injected GPU failure recovered to CPU AV1. Injected native rejection recovered to standard H.264. Both monitors, input and encrypted UDP passed. |
| Recovery/layout checks | Real TCP break recovered with an empty password and a fresh authenticated reconnect cookie; replay/revocation checks passed. Single, horizontal, negative-left and vertical layouts passed on the test VM using NLA. |
| Sleep prevention | Installed Acer client holds a logind sleep inhibitor while connected; the host account guard holds an independent inhibitor while serving the authenticated session. Both disappear on disconnect. Two owned test descriptors release independently and are close-on-exec. Screen locking and saved power policy are unchanged. |
| Build checks | Strict all-target Clippy, 183 regular Rust unit tests, two integration tests and packaged CTest pass; 16 opt-in tests remain excluded from ordinary runs. An earlier unrelated vault lock test transiently failed once and passed on rerun. |

AMD AV1 and Intel/AMD H.264 hardware were tested. NVIDIA integration is implemented but no NVIDIA machine was available. The measurements are synthetic LAN decoded-pixel timings, not physical-device feel or gaming/WAN certification. CPU-memory capture, output composition/readback and some immutable publication copies remain. New Windows/macOS regression matrices and a longer interruption soak are deferred to the next testing session.

Version remains **2026.10-3**. Both VMs and shy-pc have matching 22-file runtime manifests; the Acer has the matching client binary only. Shy-pc's physical layout was restored and locked, then the machine was shut down at the user's request. No new shy-pc users were created.

[Structured results](docs/graphics-throughput-2026-10-19.json). [Raw test evidence](docs/test-artifacts/graphics-throughput-2026-10-19).

![Decoded hardware H.264 test on the Acer at 1920 x 1080](docs/images/graphics-throughput-2026-10-19/acer-h264.png)

![Decoded native AV1 on both outputs](docs/images/graphics-throughput-2026-10-19/dual-av1.png)

## GPU AV1 decoding and reconstruction - 2026-10-19

Native FNRDP now probes **VA-API for Intel/AMD** and **CUDA/NVDEC for NVIDIA** through public system FFmpeg APIs. Selection belongs to each decoder context, with no shared global device/format state. A working hardware decode format is required; a software frame is never labeled as GPU-decoded. Unsupported devices use libdav1d automatically. On VA-API, read-only DMA-BUF imports feed an embedded OpenGL shader that reconstructs the two full-color pictures on the GPU, followed by one BGRx readback. This removes two YUV downloads and CPU chroma unpacking/reconstruction. The same owned EGL/device helper serves encoding and decoding, with independent per-output workers. Final desktop/GDI/Qt copies remain.

An active GPU failure requests one bounded CPU retry. The host starts a fresh AV1 encoder generation/keyframe; the client discards old-generation packets instead of feeding broken reference history into a new decoder. A further AV1 failure retains the existing hardware H.264, software H.264 and uncompressed compatibility recovery. The CPU override used for comparison is `FNRDP_AV1_DECODER=cpu`; normal operation probes hardware automatically. The optional QML decoder/fallback fields report the actual path. All implementation is Rust/QML plus embedded GPU shaders; Cargo dependencies and version **2026.10-3** remain unchanged.

| Check | Result |
| --- | --- |
| Identical pre-encoded packets, two outputs at 2560 × 1440 + 1920 × 1080 | CPU **19.922 ms/update**, GPU **7.921 ms/update**; approximately **60% less decode/reconstruction time**. P95: 22.651 vs 9.089 ms. Both output images match **pixel-for-pixel**, maximum RGB difference zero. |
| Decoder process CPU time | 344 CPU ticks for CPU decoding vs 25 for GPU, approximately **93% lower**. This covers 40 decoded updates and excludes encoding/PNG output; it is not a whole-desktop CPU claim. |
| Live two-output AV1 on shy-pc | GPU **26.33 decoded fps** vs CPU **20.73 fps**. P95 frame interval 51.97 vs 62.20 ms. Idle input-to-decoded-pixel samples: approximately 58-73 vs 70-95 ms. A separate final GPU run passed keyboard/pointer input on the secondary monitor too. |
| GPU failure during an active session | A test-only fault after five decoded updates triggered fresh AV1 CPU recovery. Both outputs remained visible; motion, keyboard, pointer and encrypted UDP checks passed. No session restart or password prompt. |
| Resizing and color | GPU AV1 remained active at **900 × 1350 + 1350 × 900** and **5120 × 1440**. The non-aligned 1350 × 900 full-color quality test retained 38.816 dB PSNR. Existing H.264 GPU plane/packing checks pass. |
| Network recovery | A scoped **12-second TCP reset/UDP block** resumed the existing desktop using the TLS reconnect proof, then returned to AV1, GPU decoding and encrypted UDP. Temporary filters/timers were removed. |
| Unsupported GPU | The dev VM selected **libdav1d CPU** and reported that AV1 hardware decoding was unavailable. |
| Automated checks | Strict Clippy, **178 unit tests, two integration tests and packaged CTest pass**. |

**Hardware coverage:** the RX 7800 XT validates AMD VA-API decoding and OpenGL reconstruction. Intel uses that same VA-API integration, but no AV1-capable physical Intel GPU was available. CUDA/NVDEC selection and per-device format handling are implemented, but NVIDIA hardware validation remains outstanding. The CUDA path currently downloads decoded frames and reconstructs colors on CPU; the DMA-BUF/OpenGL reconstruction optimization is VA-API-specific. Do not read these results as all-vendor hardware certification.

The live GPU/CPU comparison used headless FNRDP loopback on shy-pc, with the same GPU encoding and decoding two remote outputs. This avoids recursively capturing a client window and measures real RDP decoding/input, but does not establish physical-device feel, WAN/game performance or 60/170 fps. The fixed-packet test isolates decoder performance. The earlier AV1 section's CPU-only decoder limitation is superseded by this section. Public API reference: [FFmpeg hardware decoder example](https://ffmpeg.org/doxygen/trunk/hw_decode_8c-example.html).

All 22 runtime files match on the dev VM, test VM and shy-pc. The original physical display layout is restored and locked; shy-pc is left connected to the test VM as fnrdpqa on both displays. [Structured measurements](docs/av1-decode-2026-10-19.json) and [same-packet comparison log](docs/test-artifacts/av1-decode-2026-10-19/fnrdp-decode-final-comparison.log) preserve the results.

![Hardware AV1 decoding and GPU reconstruction on both outputs](docs/images/av1-decode-2026-10-19/connection-info.png)

![Decoded GPU AV1 motion on two independent outputs](docs/images/av1-decode-2026-10-19/dual-monitor-gpu.png)

## Native AV1 priority and fallback - 2026-10-19

Native FNRDP connections now prefer **hardware AV1, hardware H.264, then software H.264**. AV1 requires an explicitly negotiated FNRDP decoder and a working hardware encoder for every output. It uses a versioned dynamic virtual channel over the existing authenticated TLS/reliable encrypted UDP transport. Standard RDPGFX supplies the bootstrap, display changes and fallback. AV1 failure resets the graphics state and returns to H.264; it never sends H.264 bytes disguised as AV1. Unmodified Microsoft clients retain their existing H.264 path.

The native full-color format uses two AV1 4:2:0 pictures and reconstructs full color through FreeRDP's public YUV API. VA-API GPU conversion writes directly to shared encoder surfaces; AV1 uses its required 64-pixel coded-width alignment. Independent persistent Rust workers encode and decode changed outputs concurrently. Updates publish a complete desktop, with at most two unacknowledged updates and a three-second presentation timeout. Stopping the extension prevents an in-flight decoder from reactivating it. No application C++ or Cargo dependencies were added. The QML Connection information dialog now identifies the decoder and its processing time.

| Check | Result |
| --- | --- |
| Fixed 30-frame full-color quality comparison, 1350 × 900 | AV1: **701,084 bytes, 38.816 dB RGB PSNR**. H.264 AVC444v2: **1,363,500 bytes, 38.595 dB**. AV1 used **48.6% fewer encoded bytes** at comparable decoded quality. Release encode processing: 6.477 vs 7.831 ms/frame. |
| Two-monitor motion and input, 2560 × 1440 + 1920 × 1080 | Both codecs passed. Native AV1: **29.93 decoded fps**, 46.00 ms p95 frame interval. H.264: **25.46 fps**, 46.05 ms. AV1 busy input-to-decoded-pixel samples: 133-167 ms; H.264: 111-185 ms. Idle input: approximately 80-87 ms for AV1, 75-86 ms for H.264. Both used encrypted UDP. |
| Different two-monitor workload, simple moving cards | H.264 was faster: approximately **32 fps vs 24 fps**. AV1 is not universally faster. CPU decoding and desktop copies remain bottlenecks. |
| Ultrawide | **5120 × 1440** decoded correctly as one hardware `av1_vaapi` surface with GPU color conversion. No H.264 width fallback. |
| Portrait and coded padding | Live **900 × 1350 + 1350 × 900** layout remained AV1, GPU-converted, responsive and correctly sized. |
| Forced connection interruption | A scoped **12-second TCP reset/UDP block** exercised fallback and recovery. The existing desktop resumed using the standard TLS reconnect proof, then renegotiated AV1 and encrypted UDP. No password prompt. Temporary packet filters were removed. |
| Host without video encoders | The test VM rejected hardware AV1 and automatically continued with `libx264` H.264 on both physical client displays. No waiting dialog remained and mouse capture was released. |
| Idle physical machine | After disconnect, shy-pc's host had one thread and consumed **zero additional CPU ticks in five seconds**. Original physical display modes, scaling and positions were restored. |

The client currently decodes AV1 with **CPU/libdav1d**. GPU AV1 decoding is not implemented, and its benefit has not been measured. These tests do not establish near-native or 170 fps performance. The motion runs use synthetic decoded-pixel timing on a LAN; physical-device feel, WAN shaping, game streaming and a new Windows/macOS peripheral matrix were not tested. NVENC AV1 initialization/fallback code is present, but no NVIDIA hardware was available to validate it. The fixed-frame quality test is the normalized bandwidth comparison; live byte totals include warm-up/idle and varying damage.

Strict Clippy, **176 unit tests, two integration tests and packaged CTest pass**. Version remains **2026.10-3**. All 22 installed runtime files match across the dev VM, test VM and shy-pc. Shy-pc is left connected as fnrdpqa to the test VM on both physical displays. [Structured measurements](docs/av1-2026-10-19.json) and [release quality log](docs/test-artifacts/av1-2026-10-19/fnrdp-av1-codec-release.log) preserve the evidence.

![Native AV1 with hardware encoding at 5120 × 1440](docs/images/av1-2026-10-19/connection-info.png)

![Decoded native AV1 motion on two independent outputs](docs/images/av1-2026-10-19/dual-monitor-motion.png)

## GPU color conversion and parallel output pipeline - 2026-10-19

The native VA-API path now uploads BGRx once per output and uses embedded OpenGL shaders to convert colors and pack both AVC444v2 pictures directly into shared encoder NV12 surfaces. The CPU no longer builds/interleaves YUV and uploads it twice. EGL/GBM contexts and FFmpeg encoders have one owning Rust worker per output, with capacity-one queues. All changed outputs are dispatched before waiting, and every picture is collected before sending one atomic RDPGFX frame. The peer also updates its retained desktop in place, removing the full-desktop clone and second damage scan. Unchanged rows and outputs avoid copies and encoding. QML remains the interface; no application C++ was added and Cargo still has no third-party dependencies.

The GPU path probes writable DMA-BUF plane sharing before enabling it. Unsupported drivers retain CPU conversion and hardware encoding where possible, then software recovery if the encoder fails. Public system headers generate the ABI; no private Plasma structures are used. The extra declared system dependencies are libglvnd, Mesa and libva. PipeWire capture still copies into CPU memory, so this is **not end-to-end zero-copy**.

| Measurement | Before | After |
| --- | --- | --- |
| Two-output encoding benchmark, both already parallel, 2560 x 1440 + 1920 x 1080 | 36.4 ms with CPU conversion | 8.0 ms with GPU conversion, 8.3 ms p95 |
| Full native session, both moving output fixtures, same geometry | About 14.9 updates/s and 49.3 ms graphics processing | About 25-26 updates/s and 23-24 ms graphics processing |
| 1280 x 800, 60 Hz AVC444 motion | No new baseline latency measurement | 55.93 decoded frames/s, 20.17 ms p95 inter-frame gap; key-to-decoded-pixel 54-75 ms while moving and 32-41 ms while paused |
| Same single-display test using AVC420 | No new baseline latency measurement | 56.26 decoded frames/s, 20.43 ms p95 gap; input 35-54 ms while moving and 18-33 ms paused |

The microbenchmark isolates worker processing. The full-session result includes capture, transport and software client decoding on the dev VM. Neither establishes physical mouse feel or 170 delivered frames/s. GPU codec execution and client decoding/presentation still limit the demanding full-size two-monitor case.

Connection information now says **Graphics processing time** and reports **Color conversion: GPU (shared encoder surfaces)** separately from the encoder. Per the requested behavior, falling below a 170 Hz refresh ceiling does not make the bar orange. The hardware session at about 23-24 ms stays green with no warning. The graphics warning is reserved for an exponential moving average above 40 ms after at least 12 samples, regardless of encoder type. Its wording is "Graphics processing may reduce responsiveness". Network quality can still change the bar independently.

Validation passes: **174 Rust unit tests, two integration tests, strict all-target Clippy, Release fakeroot and packaged CTest**. Four opt-in hardware tests pass: decoded moving desktop colors, direct GPU plane packing against system FreeRDP within one byte for AVC420/AVC444v2 including padded sizes, wide/portrait independent decode histories and atomic frame ordering, and the bounded worker benchmark. Two opt-in live motion/input tests pass with encrypted UDP. A scoped 12-second TCP reset/UDP block recovered graphics and UDP, windowed 1024 x 768 resizing and portrait 3360 x 2560 layout passed, and clicks reached both remote output fixtures. The initial GPU-only packing test used a height below this driver's 128-pixel minimum; it was corrected to test supported sizes plus fractional-size padding. No runtime fallback was hidden by that test.

Both Linux VMs and shy-pc have the same 22 installed package files, version **2026.10-3**. Shy-pc's original physical outputs were restored while the desktop remained locked; its native client is left connected to fnrdpqa on the test VM with both actual displays. After the outgoing hardware session ended, the idle shy-pc host accumulated no CPU ticks over five seconds and had no encoder workers. No shy-pc accounts were created. Test firewall rules, timers, owned fixture applications and KWin test scripts were removed.

**Remaining:** fresh Intel/NVIDIA hardware and Windows/macOS hardware-encoder interoperability matrices are not established by these tests. NVENC and AVC444v1 retain CPU conversion, and the Mac compatibility path is retained. AV1 has only passed a separate hardware capability probe at 4480 x 1440; native AV1 negotiation and a real AV1 FNRDP session are still unfinished. Lower bandwidth alone does not establish lower input latency. End-to-end zero-copy capture and client hardware decoding remain future work.

[Structured results](docs/graphics-pipeline-2026-10-19.json).

![Decoded two-output GPU AVC444v2 test](docs/images/graphics-pipeline-2026-10-19/after-wide.png)

![Hardware encoding and GPU conversion with green status](docs/images/graphics-pipeline-2026-10-19/connection-info.png)

## Native graphics hardware, refresh rates and manual mouse capture - 2026-10-19


The RX 7800 XT on shy-pc now encodes native FNRDP sessions using system FFmpeg's VA-API H.264 encoder, including AVC444v2. The host tries accessible VA-API devices, then NVENC, and retains software recovery when an encoder cannot initialize or fails. Application policy and protocol handling remain Rust, with QML controls and minimal Qt input/screen marshalling. There are no new Cargo dependencies. The system libxcvt generates virtual display timings; no private Plasma library is linked.

The installed AMD H.264 driver accepts pictures up to 4096 pixels wide. This is not a limit on the complete desktop or on every codec supported by the GPU. Native multi-monitor graphics now give each display its own mapped surface and encoder. A **4480 x 1440 desktop uses hardware AVC444v2 for both 2560 x 1440 and 1920 x 1080 outputs**, instead of software-encoding the combined image. Larger individual outputs are divided into bounded surfaces. All changed surfaces share one frame boundary and acknowledgement; unchanged surfaces do not consume frame slots. Unequal monitor gaps have a black backing surface, mapped before being filled so the client's mapping cannot clear its update.

| Check | Result |
| --- | --- |
| Wide and portrait hardware images | Actual VA-API encoding and system FreeRDP decoding pass for 2560 x 1440 + 1920 x 1080 and 1440 x 2560 + 1920 x 1080. Colors, independent decoder history, atomic frame ordering and unchanged-output suppression pass. |
| High refresh rates | Native clients carry each QScreen refresh rate through an optional versioned control channel. Virtual modes and new capture streams reach 169.83 Hz and 74.97 Hz independently, without requiring matching physical host displays. |
| Lower refresh rates | A 60 Hz client creates 60 Hz modes. Lowering a virtual display to 60 Hz in KDE remains applied; Connection information retains its separate 169.83 Hz client maximum. Windowed 1024 x 768 resizing returns to the offscreen client's 60 Hz rate. |
| Network interruption | A scoped TCP reset/UDP interruption entered reconnecting, then recovered graphics. The offscreen client's actual 800 x 800 screen was restored; resending the synthetic wide layout restored both GPU surfaces. The temporary firewall table and cleanup timer were removed. |
| Manual mouse capture | Native Wayland capture activates. Release button, Meta+Alt+M, dialog focus loss and disconnect release it. The live test used dev VM RDP input through shy-pc's compositor into its native client. This is protocol/compositor validation, not a physical 3D application test. |
| Connection information | Shows encoder, hardware/software status, capture/refresh data and each display's current and maximum rate. Graphics processing can make the bar orange independently of low network latency. The message is exactly "Graphics processing is limiting responsiveness". |

The new pointer implementation consumes all ordinary pointer events through the public Wayland dispatcher. The initial five-listener implementation crashed on a newer compositor's pointer frame event; the corrected live capture/release tests pass. Launcher dimensions also stay positive if a compositor temporarily exposes a zero-size placeholder screen. Shy-pc's original two physical outputs were restored while its desktop remained locked, then its native client was left connected to fnrdpqa on the test VM. No shy-pc accounts were created.

**Remaining work:** automatic capture requested by another Wayland application is not implemented. Current public KWin capture/input protocols do not expose that other application's pointer-constraint state to FNRDP; manual capture is the tested path. GPU YUV conversion, zero-copy capture, client hardware decoding and a fresh NVIDIA/Windows/macOS hardware-encoder matrix remain unverified or unfinished. The Mac compatibility encoder is retained. Native AV1 negotiation and adaptive codec/bitrate selection are not implemented: a separate hardware capability probe successfully encoded 30 frames at 4480 x 1440 using av1_vaapi, but installed FreeRDP 3.32.2 has WITH_GFX_AV1 disabled. This is not an AV1 RDP test. FreeRDP documents AV1 as a [custom negotiated extension](https://github.com/FreeRDP/FreeRDP/blob/master/include/freerdp/channels/rdpgfx.h); ordinary Microsoft graphics negotiation uses the [documented RDP codecs](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpegfx/31c6e2b1-335b-4a75-9454-bb2309958c21).

**Performance limit:** a 169.83 Hz mode does not establish 169.83 delivered frames/s. The demanding wide-desktop samples still exceed that frame budget, with roughly 19-49 ms of processing in this run. CPU color conversion and frame upload remain, and the dialog correctly reports a graphics bottleneck. Synthetic standalone encoder throughput is not end-to-end latency or a gaming-readiness claim.

Validation: **173 Rust unit tests, two integration tests, strict Clippy, Release fakeroot and CTest pass**; ten environment-dependent tests are excluded from the ordinary suite, and the two hardware color/monitor tests passed separately on the RX 7800 XT. All 22 runtime files match on dev VM, test VM and shy-pc. Version remains **2026.10-3**. [Structured live results](docs/graphics-hardware-2026-10-19.json), [hardware color tests](docs/test-artifacts/graphics-hardware-2026-10-19/hardware-monitors.log), [session evidence](docs/test-artifacts/graphics-hardware-2026-10-19/session.log).

![Both hardware-encoded monitor images with the unused area black](docs/images/graphics-hardware-2026-10-19/wide-frame.png)

![Per-display current and maximum refresh rates](docs/images/graphics-hardware-2026-10-19/connection-info.png)

## Physical greeter after cold-start RDP and virtual GPU check - 2026-10-19

Reproduced the missing physical-console wallpaper after connecting as fnrdpqa from shy-pc. Qt Quick crashed the Plasma Login greeter while destroying its ListView after the last physical output disappeared during the VT switch. The login session target then stopped its wallpaper. Restarting just the greeter did not restart that wallpaper. A separate immediate boot-time reconnect could switch VTs before the greeter compositor opened DRM, leaving it permanently without an output.

New desktop startup now waits for Plasma Login's public systemd session target before borrowing the VT. It stops the greeter UI target cleanly while its output still exists, keeps its compositor alive, and starts the complete UI/wallpaper target after returning the console. An authenticated startup guard restores the locked console if the connection ends before Ready; successful setup disarms that rollback before releasing physical input. Existing desktop reconnects do not retire the greeter. Non-greeter physical sessions are excluded. These are optional systemd/logind operations for Plasma Login, with Rust owning all policy; no Plasma private library or login-manager fork is added. There is no new idle polling or fixed startup sleep.

Three fully powered-off/start cycles passed with a client waiting for the RDP port before any SSH login. Authentication arrived about five seconds after boot, before the greeter was ready; desktop graphics appeared around 9.4-9.8 seconds after boot. All three returned an active physical greeter, login UI and wallpaper, with no Qt core dumps, placeholder-screen warnings or DRM-open failures. The native client showed both monitors connected with its waiting dialog closed. A separate authenticated control-socket probe prepared fnrdptls and closed before Ready: its desktop stayed locked, the physical console returned to c1, the complete greeter remained active and fnrdpqa's connection survived. The probe's desktop was stopped afterward. Logs are in [greeter regression evidence](docs/test-artifacts/greeter-gpu-2026-10-19/cold-boot-1.log).

Removed the test VM's old, untracked `fnrdp-vm-render.conf` greeter software-rendering overrides, preserving private backups. They are not present on the dev VM or shy-pc. The remote desktop is already GPU-composited: KWin reports **virgl (Mesa Intel UHD Graphics 630)** and OpenGL ES 3.2. H.264 encoding remains **CPU/libx264**: FNRDP's encoder hardware path is unfinished, and this VirtIO-GL VM currently exposes only VA-API VideoProc, with no H.264 encoding profile. This result does not claim hardware video encoding or zero-copy capture. [GPU capability evidence](docs/test-artifacts/greeter-gpu-2026-10-19/gpu-capabilities.log).

Release packaging, strict Clippy, **167 unit tests and two integration tests**, plus packaged CTest pass. The same 22 runtime files are installed on both VMs and shy-pc. Version remains **2026.10-3**; shy-pc is left connected as fnrdpqa. No fresh Windows/macOS peripheral matrix or physical-user password sign-in was performed in this pass.

![Physical user selector and wallpaper restored while RDP remains connected](docs/images/greeter-gpu-2026-10-19/after.png)

## Shared microphones in KDE's audio tray - 2026-10-19

KDE Audio settings listed the shared microphones, but the tray's Devices page hid them because PipeWire marked the pipe sources as software-only virtual devices. This affected tray filtering, not microphone enumeration or the second monitor's panel clone. The host now identifies redirected endpoints as client-backed network audio devices using standard PipeWire properties (`node.network=true`, `node.virtual=false`, `device.class=sound`). This applies to named native devices and standard RDP playback/microphone endpoints. No Plasma preference or physical desktop configuration is changed, and production code has no Plasma audio library dependency.

The installed tray model/filter on the test VM returned **zero input devices before, three after**, matching KDE Audio settings. A real popup on the secondary monitor now displays Input devices. Three speakers remain, with no extra microphone output sink. A disposable standard-channel endpoint fixture also passed the filter and carried a generated 440 Hz tone (spectral ratio 1.00000). No physical microphones were recorded. The read-only QML probe uses the installed KDE model only for QA; it is not packaged with the application. A fresh Windows/macOS microphone matrix was not repeated.

Release packaging, strict Clippy, 166 unit tests, two integration tests and packaged CTest pass. All 22 runtime files are synchronized on the dev VM, test VM and shy-pc; version remains **2026.10-3**. Shy-pc is left connected to the test VM as fnrdpqa. [Filter evidence](docs/test-artifacts/audio-tray-2026-10-19/filter-results.log).

![Secondary monitor audio tray now includes input devices](docs/images/audio-tray-2026-10-19/secondary-tray.png)

## Certificate keys, authenticated replacement and mouse side buttons - 2026-10-19

The certificate window handles Enter and Numpad Enter as Connect, and Escape as Cancel. The shortcuts are scoped to that window and ignore key repeats. Connect uses the same Remember choice as its button; clicking outside still does not cancel. Native input checks on shy-pc passed Enter from the fingerprint and Cancel button, Numpad Enter from the Remember checkbox, and Escape from Cancel.

An active per-account worker previously waited six seconds and dropped a second connection before it could authenticate. The worker and root PAM broker now admit at most eight concurrent sign-in/control sockets. Only successful authentication can request the exclusive desktop lease. The previous connection receives standard `ERRINFO_DISCONNECTED_BY_OTHER_CONNECTION`, and the replacement waits for its input, display, device and PAM cleanup before touching the desktop. Physical takeover invalidates all earlier pending peers. Each root control socket retains its own physical-input lease, preventing a pending/closing socket from releasing another login's protection. Desktop state remains exclusive; this does not create a second desktop for the same account.

Live NLA and TLS/PAM replacements passed. A wrong NLA password was rejected while the owner stayed connected. A wrong TLS password remained confined to the isolated sign-in screen with resource channels closed, while its existing owner stayed connected. Replacing one account left a different account connected. Tests cover the admission limit, serialized cleanup, physical-generation cancellation, and handover timeout. Full-worker-replacement reconnect grants retain the earlier documented limitations.

Mouse Back/Forward now use standard RDP extended mouse events on both client and host. Qt only marshals a wider input command value; translation, queuing and protocol dispatch remain Rust. Focus-loss cleanup releases both extra buttons, and hover coalescing preserves movement while they are held. The host advertises support and sends the buttons through Wayland fake input. A native test on shy-pc navigated an owned Firefox profile in the VM through **A > B > C > Back to B > Forward to C**. The test browser and temporary compositor observer were stopped afterward.

Release `make fakeroot`, strict all-target Clippy, **166 Rust unit tests and two integration tests** pass. Eight opt-in live tests are excluded from the ordinary suite. No fresh Windows/macOS side-button matrix was performed in this pass. Version remains **2026.10-3**; all 22 runtime files match on the dev VM, test VM and shy-pc.

![Back returns Firefox to page B](docs/images/keys-takeover-2026-10-19/browser-back.png)

![Forward returns Firefox to page C](docs/images/keys-takeover-2026-10-19/browser-forward.png)

## Waiting dialog and per-monitor Quick settings - 2026-10-19

Reproduced on shy-pc: the session reported connected and its desired progress visibility was false, but the native waiting popup still reported opened and remained on screen. The old test snapshot only checked desired visibility, so it missed the leftover popup. The live dialog was closed without disconnecting the desktop.

The waiting dialog now stays inside the main session window and uses explicit open/close calls when connection progress changes. Its empty header/footer are removed, padding is reduced to 16 pixels, and the spinner is 32 pixels. Wrapping and content sizing remain available for translations. The same gray tint remains on both monitors during recovery; local session controls remain usable. Test snapshots now report actual popup visibility/opened state as well as the desired state.

Fresh client connections, a cold `fnrdpqa` desktop startup, a scoped TCP interruption followed by automatic recovery, manual disconnect, and a refused connection to a local closed port passed on shy-pc. The actual waiting popup and both tints cleared after recovery, disconnect returned to the launcher, and the refused connection showed an error with no waiting popup or satellite windows. The temporary firewall table and cleanup timer were removed. Release `make fakeroot`, packaged CTest (161 unit tests plus two integration tests), and the two-output QML regression pass. [Lifecycle evidence](docs/waiting-dialog-2026-10-19.json).

Quick settings lists remote pixel dimensions separately for each monitor: **DP-1: 2560 x 1440** and **HDMI-A-1: 1920 x 1080**. It uses the active remote view crops, preserving mixed-DPI and portrait dimensions. A single display retains the existing remote-desktop size. The multi-monitor regression verifies these dimensions against the negotiated monitor layout. This is a client-only update; host services did not need restarting. Version remains **2026.10-3**.

## Remote cursor shapes - 2026-10-19

The host now forwards remote pointer images separately from video using standard RDP pointer updates. Text, horizontal resize, open/closed drag hands, crosshair and hidden-pointer states were received by FNRDP from both virtual outputs. Spectacle was explicitly run on Wayland and its rectangular selection emitted the expected crosshair. A TCP interruption reconnected automatically, recovered encrypted UDP and passed the cursor checks afterward. Cursor position is not sent back to the client, so the host does not move the local pointer.

Rust reads the compositor's public [PipeWire cursor metadata](https://docs.pipewire.org/structspa__meta__cursor.html), validates dimensions, offsets and stride, converts premultiplied alpha and produces [RDP pointer updates](https://github.com/FreeRDP/FreeRDP/blob/master/include/freerdp/pointer.h). It negotiates larger pointer support and fits images to older clients' limits. The existing Qt adapter retains the opaque `QCursor` value for newly created monitor views; an immediate before/after view-recreation check verified matching cursor type, dimensions and hotspot on both windows. No client companion is required. The additional system dependency is `libpipewire`; Cargo still has no third-party dependencies.

Cursor-only capture buffers are excluded from the video image. A brief metadata handover between outputs does not immediately blank the local pointer. Cursor readers and their event loops are created only for active desktop capture and are destroyed with it.

The images below are actual decoded cursor payloads received by the client, not desktop screenshots:

| Arrow | Text | Resize | Drag | Capture |
| --- | --- | --- | --- | --- |
| ![Arrow](docs/images/host-cursors-2026-10-19/arrow.png) | ![Text](docs/images/host-cursors-2026-10-19/text.png) | ![Resize](docs/images/host-cursors-2026-10-19/resize.png) | ![Drag](docs/images/host-cursors-2026-10-19/drag.png) | ![Capture](docs/images/host-cursors-2026-10-19/capture.png) |

Validation: **161 Rust unit tests and two integration tests pass**, including a round trip through the system FreeRDP pointer decoder. Eight opt-in live tests are excluded from the ordinary suite. Strict Clippy, Release `make fakeroot`, packaged CTest and the standalone Rust pointer/clipboard probes pass. [Detailed results](docs/host-cursors-2026-10-19.json).

The Mac and shy-pc's physical desktop were locked during the final checks. The result covers compositor input, received protocol images and Qt cursor values; a fresh Mac/Windows mstsc cursor matrix and physical mouse feel are not claimed. Large-cursor fallback has unit coverage; the live theme used 32-pixel images. Hardware video encoding remains unfinished.

## Session controls, physical logout and named audio devices - 2026-10-19

This follow-up uses Plasma 6.8 on both Linux VMs. The test VM now exposes four CPUs and the dev VM sixteen. Shy-pc is the two-monitor native client, with different output sizes and 125%/100% scaling. Encoding remains software-based.

- A desktop started by RDP now returns the physical console to the login manager when it ends, including a normal physical logout. Privileged cleanup checks the active VT and its owner before switching. A physical `sy` login followed by logout returned to the greeter while another account's RDP connection retained the same worker and TCP connection. Seven test users remain; the missing user tiles were the greeter's automatic switch to a manual username form above seven users, not an FNRDP user-hiding rule. Removed inactive test accounts were privately backed up.
- The waiting/reconnect tint covers both monitor windows. Local session controls remain usable while remote input is disabled. A scoped network interruption verified minimize/restore during the tint and automatic recovery afterward. Clicking outside information/quick settings on the other monitor dismisses them. Certificate confirmation retains its separate cancellation rules.
- Fullscreen minimize hides the satellite windows and minimizes the primary as a group. Restore brings all outputs back. The client waits for queued Wayland activation/configure events to settle, and activation no longer steals focus from a pressed toolbar button. Live checks use KWin's authoritative minimized state, rather than Qt's fullscreen visibility value, which can remain unchanged while minimized.
- Moving the connection bar across outputs retains the original mouse grab but paints only the destination bar. Held drags across the boundary, one logical pixel on either side, reverse crossings and release were checked. There is no leftover bar on the source display.
- During authenticated RDP, only that user's KDED `devicenotifications` module is temporarily suspended and restored on disconnect. That module also handles device attachment notices, so those notices are paused for the remote user too. Other users and notification modules are unchanged. Cleanup uses D-Bus without auto-starting KDED in a logged-out account.
- **Passthrough this computer's microphones** now uses an optional native FNRDP audio channel to expose each client recording device as a real source, and each client speaker as a real sink. Names and initial defaults are preserved; the remote user can choose independently. New devices do not overwrite a manual remote choice. Capture starts only while an application uses the recording device. A microphone is no longer implemented using an extra playback sink.

Native audio validation: three real microphones and three real speaker endpoints were enumerated from shy-pc. Two dummy recording sources and two dummy output sinks simultaneously carried distinct 440/880/1000/1600 Hz signals. All four captured signals passed amplitude and crosstalk checks. Hotplug, default preservation, removal, disconnect cleanup and a name containing Hebrew, quotes and an apostrophe passed. Test audio did not record the physical microphones. The installed host restored KDED device notifications and removed all native audio endpoints after disconnect. Shy-pc's idle host broker retained zero input-device descriptors and no relay devices.

**Limits:** named endpoint enumeration requires FNRDP on both ends. Unmodified mstsc and macOS Windows App use standard single-default AUDIN/RDPSND, rather than the native multi-device extension. Hiding the host's physical sound hardware inside an existing same-user physical audio server is not completed by this change. Different-user audio servers remain separate. Hardware encoding and the previously documented full-worker-replacement reconnect grant remain outstanding. Remote cursor shape forwarding is covered by the later cursor follow-up above.

Validation: 155 Rust unit tests, two integration tests, strict all-target Clippy, Release `make fakeroot` and packaged CTest pass. Eight opt-in environment tests are excluded from the ordinary suite. The cross-output drag regression checks the old bar before release as well as its final placement. Synthetic pointer tests and compositor observations are not a measurement of physical mouse feel.

![During the held cross-output drag, the source monitor has no connection bar](docs/images/host-audio-session-2026-10-18/bar-drag-primary.png)

![Only the destination monitor paints the dragged connection bar](docs/images/host-audio-session-2026-10-18/bar-drag-secondary.png)

![Named devices exposed through the native audio channel, including disposable fixtures](docs/images/host-audio-session-2026-10-18/native-audio-devices-with-fixtures.png)

![Physical logout returns to the protected login screen](docs/images/host-audio-session-2026-10-18/physical-logout-greeter.png)

![The primary output is tinted during reconnecting](docs/images/host-audio-session-2026-10-18/waiting-primary.png)

![The secondary output receives the same reconnect tint](docs/images/host-audio-session-2026-10-18/waiting-secondary.png)

## Restart routing, input backlog and two physical displays - 2026-10-18 follow-up

Version remains **2026.10-3**. The Plasma 6.8 test VM was used as host, macOS Windows App as one client, and shy-pc as an explicitly authorized two-monitor FNRDP client. Shy-pc's DP-1 is 2560 x 1440 at 125%; HDMI-A-1 is 1920 x 1080 at 100%. The VM was rebooted, but still exposes only two CPUs, including in its CPU-present mask. These are **two-CPU results**, not a four-core benchmark. Its remote compositor uses llvmpipe and H.264 encoding remains software-based.

Changes in this pass:

- Explicit account routing hints wait for the matching worker instead of falling through to another account during startup. A hintless TLS connection that reveals a different account in encrypted Client Info receives standard RDP server redirection before any desktop or resource channels open. The redirected account still authenticates normally. Account discovery prepares all changed accounts before one systemd reload.
- Host input processing drains ready protocol messages in a bounded batch before expensive video encoding. Only obsolete button-free hover positions are coalesced. The FNRDP client's input queue also keeps the newest pending hover instead of replaying historical positions after decoding stalls; clicks, keyboard, wheel and drag samples retain their order. A 1,000-movement regression checks this ordering.
- The TLS sign-in card centers on the client's primary monitor, including normalized negative origins and portrait geometry. It no longer centers across the combined framebuffer.
- Additional remote outputs receive temporary copies of the main Plasma panel through the public scripting interface. Existing user panels are preserved. Copies retain panel orientation and settings, and use the main panel's actual logical thickness. The initial importer used a 72-pixel default instead of the source's 44 pixels; correcting this gives the 1080p display a single tray row.
- The remote compositor's shake-cursor effect is suspended only during authenticated RDP and its previous runtime state is restored afterward, including interrupted-session recovery. There is no persistent preference change or idle KWin polling. The client's local effect remains available. **The stationary-pointer graphics tests below deliberately re-enabled the remote effect**, so hiding it is not counted as fixing redraw corruption.
- Visible audio device labels are now **Remote Desktop** and **Remote Desktop Microphone**. Internal routing identifiers remain unchanged. Quoted properties were verified against PipeWire, then the installed host created a real RDP playback device with the correct label.

Live observations:

| Test | Result and scope |
| --- | --- |
| Mac hintless retry while the intended account worker starts late | Standard redirection returned it to `sy`; TLS + PAM and AVC444v2 recovered without restarting Windows App. No unrelated desktop was exposed. |
| Full host/router restart, repeated | Mac automatically returned to the intended desktop. A complete guest reboot also recovered the Mac connection. This does not simulate restarting the physical LAN router. |
| Two physical client displays | FNRDP projected one remote output on each physical display, with a combined 4480 x 1440 framebuffer and encrypted reliable UDP. User also confirmed dual-monitor behavior. |
| Stationary pointer, locator enabled, two displays | Two 20-second animation cycles, settled images, and samples during motion showed no stale black blocks in the inspected frames. Independent compositor screenshots versus decoded output measured SSIM 0.997787 on the main display and 0.997308 on the secondary, excluding the client connection bar. An unchanged region during animation measured 0.998065. These are lossy-video comparisons, not pixel-identical or exhaustive correctness proofs. |
| Stationary pointer, locator enabled, one display | Settled 2560 x 1440 decoded output measured SSIM 0.997800 against the independent compositor screenshot. |
| Panel removal during two-to-one transition | Testing exposed a Plasma 6.8 crash when querying `Panel.height` for a panel whose screen no longer exists. The adapter now avoids geometry reads on orphan panels, removes owned mirrors before changing outputs, and keeps scripting wrappers local to each call. Two complete two-to-one-to-two cycles passed with the same plasmashell PID, 101514, and no new coredumps. |
| Cursor-effect cleanup | An intentional disconnect restored the remote effect and removed its journal. A fresh authenticated session automatically suspended it again; the local client's effect stayed loaded. The final session was left connected with the remote effect off. |
| Installed client smoke checks | Windows 10 and Windows 11 connections reported Extended NLA/CredSSP and active resource capabilities after restarting with the final installed client. Mac recovered automatically after the final host update and its pointer counter responded. This is not a repeat of the full peripheral matrix. |

The underlying input backlog and the captured enlarged cursor were separate problems. Low frame rates alone do not justify stationary-screen corruption. Dynamic cursor shapes, GPU encoding/zero-copy capture, a four-CPU comparison, WAN/router-reboot testing and broader physical rotation/hotplug coverage remain further work. The inspected frames passing does not establish that every prior user artifact has been eliminated.

The native FNRDP client reached the TLS password gate after a complete worker/service replacement; the final native connection was freshly authenticated. Password-free recovery across that full restart remains open. Ordinary socket-loss recovery is a separate test. A fullscreen test application retained stale output geometry after output replacement and was relaunched to produce the final Mac screenshot; full application-geometry recovery is not established by that photo.

Final build validation: 151 Rust unit tests and two integration tests passed, with eight opt-in live tests excluded. Strict all-target Clippy, release fakeroot staging and packaged CTest passed. All 22 packaged runtime files match across the dev VM, test VM and shy-pc; version remains 2026.10-3. Shy-pc's idle host seat broker has zero input-device descriptors and zero input relays while its separate client is active.

![Primary-monitor sign-in placement](docs/images/host-restart-2026-10-18/login-primary.png)

![Two-monitor redraw target while the pointer was stationary and the effect enabled](docs/images/host-restart-2026-10-18/dual-stationary-animation.png)

![Compact 1080p panel with a single tray row](docs/images/host-restart-2026-10-18/panel-1080-single-row.png)

![Mac connection after the final host update, with a successful pointer click](docs/images/host-restart-2026-10-18/mac-after-final-update.png)

## Mac scaling and surface recovery - 2026-10-18 evening

Supported host baseline: **Plasma 6.8 and later**. This pass used Windows App **11.3.7 (3040)** on macOS **26.5.2**, the test VM at `192.168.0.24` with Plasma **6.8.0**, and the dev VM at `192.168.0.93`, which still has **6.7.5**. The latter's failures are compatibility notes, not release blockers. No RDP tests were run on shy-pc during this pass. Version remains **2026.10-3**; implementation changes are Rust/QML with no new dependencies.

Two host defects were reproduced and corrected:

- The active-layout watchdog treated a user-selected remote scale as damage and restored 100% about one second later. It now adopts scale/position changes only for the remote outputs it owns. Pixel-to-logical pointer mapping follows each monitor's scale, including fractional scales and negative origins. Live resizing preserves that choice. A small private per-account scale preference also preserves it when a connection recreates the remote outputs; physical display ownership and geometry remain in the separate recovery journal.
- Recreating a graphics surface reused the system H.264 encoder's previous-picture history. An unchanged desktop could therefore produce no complete first picture for the new surface. Recreating the public encoder context clears that history. The new regression failed before the fix with AVC444v1 returning zero on the recreated surface, and passes for both AVC444 variants afterward. This explains a real host path to missing/black regions; it does not establish that every photographed artifact had that cause.

Live output transactions also retry briefly. If KWin rejects a candidate resize before it is committed to RDP, the candidate is dropped and the existing desktop, input and graphics connection remain available. The 6.7.5 rejection branch was not successfully retested after this safeguard; the 6.8 success path was.

| Test | Observed result |
| --- | --- |
| Remote 100%, 125%, 150%, 200% | Scale remained applied; visible pointer-counter clicks passed at each scale. |
| Retina windowed live resize | Passed at 150%; final build changed 2004 x 1220 to 1704 x 1040 without losing scale or pointer alignment. |
| Real TCP socket reset | Automatically resumed the existing session without a password prompt; 150% remained applied and clicking worked. This Mac run does not independently prove an empty-password reconnect grant, since Windows App can retain credentials in memory. |
| AVC444v2 animation and popup dismissal | Visible motion and clean menu dismissal in the observed samples, including after resize and reconnect. |
| Scoped 5% TCP packet loss for 45 seconds | Desktop/menu interaction continued and repainted cleanly; counters recorded at least 178 incoming and 343 outgoing packets dropped. Cleanup timer removed the temporary rules. This was a controlled LAN test, not the bus/mobile network. |
| Unicode text clipboard Mac to host | English, Hebrew, Greek, Japanese and emoji arrived through the native clipboard. |
| Text clipboard host to Mac | Host clipboard and native TextEdit contained the same sentinel; saved RTF evidence is under `docs/test-artifacts/host-mac-scaling-2026-10-18/`. |
| Native FNRDP after installation | Existing Windows 10, Windows 11 and test-host clients were restarted with the installed build; all reported connected. This is a reconnect smoke check, not a repeated peripheral matrix. |
| Dev VM 6.7.5 | Initial AVC444v2 desktop visible; KWin rejected live output configuration while its physical session was inactive. Further certificate approval was blocked during the earlier comparison. This remains outside the supported baseline. |

**Still partial or unresolved:**

- After restarting the entire host/router during this campaign, the Mac recovery attempt reached an unrelated account's password gate rather than the intended account. No other account's desktop was exposed. A subsequent fresh connection stalled graphics acknowledgements and Windows App became unresponsive. Restarting Windows App restored AVC444v2 on the identical host build, and a later clean disconnect/reconnect in that same new client process passed. The full-service-restart/account-routing/client-state interaction still needs a dedicated fix; normal socket-loss recovery passing does not cover it.
- Mac negotiated **TCP** in these runs; no UDP offer was observed. The photographed black blocks are not established as normal UDP loss. Reliable transport loss should not be accepted as a reason for persistent corrupted desktop content.
- Mac TextEdit offered RTF plus plain text, while the Qt Quick target pasted plain text. HTML/RTF formatting interoperability is not a pass. Image/file clipboard, file drops, printers, microphone, smart cards, USB, multi-monitor placement and files over 4 GiB were not revalidated from this Mac during this pass.
- Synthetic modifier shortcuts did not arrive reliably in the automation. Ordinary text, clipboard buttons and pointer tests were used instead; physical keyboard shortcut behavior is unverified here.
- Dynamic remote cursor shapes, hardware encoding and the earlier intentional-disconnect cookie-revocation assertion remain unfinished. The prior duplicate captured cursor fix is retained; the glowing pointer in automation photos is the automation indicator.
- These VMs are CPU limited: the 1704 x 1040 synthetic fixture measured roughly 80-85 ms encoding per frame and about 10 fps in one sample. This is not evidence of near-native performance or old-hardware capacity.

Validation: **148 unit tests and two integration tests passed**, eight opt-in live tests excluded; Release `make fakeroot`, packaged CTest, strict all-target Clippy and whitespace checks passed. The failed packed AVC444 experiment was removed rather than shipped. Temporary trace settings and packet-loss rules were removed.

![Final installed AVC444v2 session after another network recovery at 150%](docs/images/host-mac-scaling-2026-10-18/test-vm-final-avc444v2-150.png)

![Clean redraw after scoped packet loss](docs/images/host-mac-scaling-2026-10-18/test-vm-packet-loss-150.png)

Additional photographs: [125%](docs/images/host-mac-scaling-2026-10-18/test-vm-125.png), [200%](docs/images/host-mac-scaling-2026-10-18/test-vm-200.png), [Retina resize at 150%](docs/images/host-mac-scaling-2026-10-18/test-vm-retina-resized-150.png), [Mac TCP information](docs/images/host-mac-scaling-2026-10-18/mac-tcp-info.png), [Unicode clipboard](docs/images/host-mac-scaling-2026-10-18/mac-to-host-unicode.png).

## Synchronized installation - 2026-10-18

The dev VM (`192.168.0.93`), test VM (`192.168.0.24`) and physical `shy-pc` (`192.168.0.129`) now have the same Release runtime, including the evening Mac scaling/surface fixes and the earlier cold-start and idle-input changes below. All **22 packaged files** match the common [SHA256 manifest](docs/deployments/2026-10-18-runtime.sha256), including the client, host, CUPS backend, KCM, QML assets, service units and PAM service definitions. Configuration, credentials and desktop sessions are preserved. Installed host SHA256: `faca57a27485352768dd8a2b9c4656aecef44e2494d0125cdaf269fabe3adab8`; client: `d7b95320fec187305ac735f2c1499617fc4ab907ee3d5bf4c3f4130e12627bcb`. Shy-pc received the common installation only; no RDP tests were run there in this pass. Its idle broker held zero input-device descriptors and created no input relay devices after installation.

The **Remote Desktop** KCM was registered under a nonexistent `connectivity` category, which hid it from System Settings despite successful plugin discovery. Its parent is now the installed Plasma `network` category. The corrected module is installed and discovered on all three machines, with settings caches refreshed. An already-open System Settings window must be reopened to rebuild its sidebar.

Release `make fakeroot`, packaged CTest (148 unit tests and two integration tests), strict all-target Clippy and whitespace checks passed. This synchronizes the installed release; the bounded Mac test limitations and separate unresolved live recovery assertion below still apply. [Deployment record](docs/deployments/2026-10-18.json).

## Physical desktop input stalls - 2026-10-18

On `shy-pc`, mouse, keyboard and apparent desktop freezes recurred roughly every three seconds with no RDP connection. Stopping FNRDP removed the stalls; starting only the physical-seat broker and its account guard reproduced them. A kernel stack sample caught the broker blocked in `evdev_release` / `synchronize_rcu_normal` during `close`. Its periodic scan was opening and closing its own virtual input devices on the same thread that forwarded the grabbed physical devices.

The Rust fix checks sysfs names and capabilities before opening evdev nodes, skips virtual relays and sound-only devices, and leaves physical input entirely ungrabbed while no remote desktop or startup lease exists. The broker grabs devices before acknowledging a startup lease. Remote ownership is published before that lease is released, preserving protection across startup and simultaneous remote users. Idle seat polling is also skipped.

Installed on `shy-pc`: SHA256 `af5d4c341d627a56fdfc9999db5678972126ddc77669cec2ed5bdf143b8792e2`. All host services are running, TCP 3389 is listening, and repeated checks show zero virtual input relays and no input-device descriptors held by the broker. The physical user reports smooth operation with hosting re-enabled. 144 unit tests, two integration tests, strict all-target Clippy and the Release host build passed, including new device-selection and last-remote-account coverage; eight opt-in live tests were excluded. The other machines and paused RDP compatibility campaign were not changed by this fix.

## Mac AVC444 and cold-start follow-up - 2026-10-18

The 25-minute Mac follow-up is a bounded compatibility pass, not an exhaustive certification. The same host binary was installed on the development VM (`192.168.0.93`), test VM (`192.168.0.24`) and physical `shy-pc` (`192.168.0.129`): SHA256 `8bfbcffa6bebf267741cc5b53fff62cb28c6e60b6d72ad65971513f27f830404`.

- **Fixed/workaround:** macOS Windows App acknowledged AVC444 frames while showing black. Separate luma/chroma commands now share one frame boundary. macOS uses the interoperable system encoder automatically; the low-delay encoder still produces black there, including an unsuccessful High-profile experiment. This is a compatibility workaround, not a proven root-cause correction in that encoder.
- **Rendering:** H.264 wire rectangles now cover the whole encoded surface, and system-encoder AVC444 conversion uses the full source region. The system fallback pads odd dimensions instead of rejecting them. A transient menu-fragment failure was observed during experiments; the final test-VM fixture showed clean motion and popup dismissal. Longer stress testing remains necessary.
- **Cursor:** desktop capture no longer embeds a second cursor behind the client's pointer. Dynamic remote cursor shapes are not yet forwarded by the host; the ordinary client pointer remains. Automation's pointer indicator must not be mistaken for a second captured desktop cursor.
- **Mac test VM:** visible AVC444v2, animated fixture, ASCII keyboard input and a verified pointer counter increment. Synthetic modifier-key chords did not execute reliably, so clipboard roundtrip and shortcut results are inconclusive, not passes.
- **Mac shy-pc:** visible AVC444v2 at **1920 x 1200 (16:10)** with the live animated fixture. Sample host measurements were about 14 ms encoding/frame; these are synthetic fixture measurements, not a near-native or old-hardware performance claim.
- **Mac limitations:** the client advertised no HTML/RTF/file clipboard formats in the observed runs. Rich-text/image/file transfer, drag/drop, audible audio, microphone, printers, smart cards, USB, multi-monitor placement and large files were not revalidated across all three machines during this bounded pass. No UDP offer was observed from this Mac client; these Mac runs used TCP.
- **Windows/native:** earlier Windows 10/11 and native results below remain historical. The entire device matrix was not rerun with this graphics patch. Windows 11's existing cold-start test resumed with a valid grant, but a later minimized/restored window showed black before resize; this needs another dedicated regression pass.

Automated validation: **142 Rust unit tests**, two integration tests, strict all-target Clippy, Release `make fakeroot` and packaged CTest passed. Eight opt-in live tests were excluded from the ordinary unit suite. Changes use Rust/QML and existing public system-library APIs, with no new dependencies. Version remains **2026.10-3**.

An additional opt-in TLS recovery probe at 16:59 passed real TCP-loss recovery with an empty password and rejected replay of a consumed cookie, but failed its final intentional-disconnect revocation assertion. This remains an unresolved live-test failure, separate from the passing ordinary suite; the Mac follow-up does not establish that behavior as fixed.

Earlier cold-start work completed before the timed Mac pass: the display-manager PAM callback now recognizes only the exact system-manager cgroup of FNRDP's remote desktop startup and avoids falsely treating it as physical takeover. Real physical takeover still revokes grants. Eight fresh-account starts, including six accounts across three guest OS reboots, issued their first reconnect grants. The no-first-image client recovery ceiling is 15 seconds, not an added delay. One transient black wallpaper was observed and not reproduced in later cycles; it is not declared universally eliminated.

Screenshots: [test VM](docs/images/host-mac-2026-10-18/test-vm.png), [shy-pc](docs/images/host-mac-2026-10-18/shy-pc.png).

## Windows 11 and Plasma sign-in - 2026-10-18

Version remains **2026.10-3**. Windows 11 Pro build 26100 at `192.168.0.30` is now available. These results supersede the earlier "Windows 11 not tested" limitations for the cases below; they do not extend the earlier device/file tests to Windows 11.

| Case | Result |
| --- | --- |
| FNRDP to Windows 11 | **Pass.** Extended NLA/CredSSP, RDPGFX with AVC available, and certificate-bound encrypted reliable UDP. Windows server event 135 confirms UDP. The final installed client was restarted and reconnected. |
| Windows 11 security negotiation | Offers `0x0b` and `0x03` select Extended NLA and NLA respectively. TLS-only and explicit legacy offers receive `NLA required`; a request without negotiation data is reset. This is the current server's NLA policy. Windows 11's client can still use TLS to our host. |
| Windowed live resize and fullscreen | **Pass.** Remote size changed from 2048 x 1152 to 1500 x 975 for a 1000 x 650 logical client window at 150% display scaling, then returned to 2048 x 1152. Remote Notepad accepted input afterward. One virtual client display was tested. |
| FNRDP background UDP recovery to Windows 11 | **Pass.** TCP reset and staged packet filtering: outage 13:53:28, TCP available 13:53:33, UDP available 13:53:40, Windows event 135 confirmed UDP at 13:53:48 on attempt three. TCP source port 47110 and client PID/FD stayed unchanged during the later handover. No password was entered. A longer UDP block exhausted three attempts and correctly retained TCP. These simulate interruptions on wired VMs, not physical Wi-Fi. |
| Windows 11 mstsc to FNRDP Host | **Pass.** Fresh account `fnrdpwin11` was created normally with no FNRDP user configuration or NT verifier. TLS + PAM signed into its current Linux password and started a protected desktop; the physical console remained at the greeter. Host logs confirm AVC444v2 and encrypted UDP. No companion is required. |
| Incorrect password and themed sign-in | **Pass.** Real PAM rejection displayed the error below. The correct password then succeeded by clicking the relocated Sign In button. The normal screen has no security hint or security icon. KDE colors, the FNRDP icon, native controls, wrapped text and content-sized card replace fixed painted controls. Rust still owns the password; QML receives only its length. Click bounds come from the rendered button. KDE settings writes are confined to a private disposable directory, preserving the host's read-only home restriction. |
| Windows 11 mstsc recovery with an existing desktop | **Pass with automatic reconnection enabled in the test profile.** Packet filtering ran from 14:25:50 to 14:26:00. The client detected disconnection at 14:26:08 and resumed using the standard proof at 14:26:19; AVC444v2 graphics returned to UDP at 14:26:21. The original QML fixture survived. Earlier test profiles omitted `autoreconnection enabled:i:1` and did not retry. |

**Historical issue, superseded by the cold-start follow-up above:** the first desktop startup previously invalidated its own reconnect grant through a false physical-takeover marker. Windows 11 TLS support itself was not the failure.

**Not established by this run:** physical multi-monitor behavior, WAN/game performance, Windows 11 printer/microphone/smart-card/USB forwarding, rich clipboard/drag-and-drop and files over 4 GiB. A reused clipboard QA executable could not launch on this fresh Windows installation because its test runtime was missing; this does not demonstrate an application clipboard failure. Microphone channel diagnostics remain in the host log. Channel readiness and silent PCM traffic alone are not device passthrough tests.

140 Rust unit tests, two integration tests, strict all-target Clippy, Release `make fakeroot`, packaged CTest and diff whitespace checks passed. Changes are Rust/QML only, with no new dependencies. Both Linux VMs have matching final installed binaries; existing unrelated sessions were preserved. Detailed results: [Windows 11 evidence](docs/host-windows11-2026-10-18.json).

These two images are the actual host-rendered frames from the live Windows 11 TLS connection, before graphics encoding:

![Plasma sign-in without the explanatory hint](docs/images/host-windows11-2026-10-18/signin-clean.png)

![Actual incorrect-password response](docs/images/host-windows11-2026-10-18/signin-wrong-password.png)

![Windows 11 after background UDP recovery](docs/images/host-windows11-2026-10-18/windows11-udp-recovered.png)

## Checkpoint and remaining work - 2026-10-18

Graphics are at a tested checkpoint: enhanced H.264/RDPGFX and encrypted reliable UDP are preferred, with TCP and codec recovery paths. The mstsc reconnect black screen, false Windows UDP failures and slow initial graphics handover were fixed in the current follow-up. This does not establish production readiness or near-native performance on physical hardware or WAN links.

Deferred graphics improvements:

- GPU encoding/decoding and zero-copy capture.
- MS-RDPEUDP2/version 3, FEC reconstruction and lossy DTLS.
- WAN loss/jitter and sustained-load measurements, physical multi-monitor/high-DPI coverage, and separate AVC444v1, uncompressed RDPGFX and plain bitmap-only interoperability runs. NSCodec without RDPGFX has now passed a live test.
- Game rendering and streaming on virtual outputs, after the desktop work.

Other remaining host/client work:

- **Authentication:** TLS + PAM now uses the current Linux password without enrollment or password-change hooks. Optional NLA still needs an explicit verifier update after an external password change. Expired-password changes during RDP sign-in, PAM multi-step/MFA conversations, directory accounts, Kerberos/AD, Extended NLA, Remote Credential Guard and Windows Hello remain unimplemented or untested.
- **Devices:** implement smart cards, serial/USB and cameras. Broaden physical audio/Bluetooth/hotplug testing and compressed audio support. Validate real printers and advanced options, and isolate redirected-printer enumeration between accounts.
- **Drag and drop:** improve native drop behavior for arbitrary applications, unopened folder targets and drag-out. Ordinary mstsc does not forward the tested local Explorer drag; Copy/Paste works without a helper. Do not count a removed Windows companion as supported functionality.
- **Desktop/layout polish:** fix client geometry when started while its own console is locked, reduce cold resize latency, test mixed DPI/rotation/hotplug, and improve exact window-placement restoration. Recovery onto surviving outputs already works.
- **Filesystem/clipboard resilience:** resume interrupted transfers, consider snapshots for files changed during copying, and document platform-specific filesystem semantics. Files over 4 GiB and removal of the old clipboard size ceiling are already tested, not pending implementation.
- **Deployment and compatibility:** IPv6 listening, gateway hosting, Flatpak packaging, broader compositor/update testing, and security review of the authentication, privileged helpers and protocol parsers. Hostname conflict handling and full NetBIOS registration remain outside the current short-name responder.

Logged-out desktop startup with the physical console locked, simultaneous different users, same-user physical takeover, basic audio/printers, large-file transfers and session recovery already have passing results below. Multiple independent remote desktops for the same username remain unsupported. Hardware and broader compatibility checks are still needed; passing VM tests should not be read as universal device support.

## Background UDP availability and three-failure limit - 2026-10-18

Version remains **2026.10-3**. This section supersedes the requirement to reconnect again before a TCP fallback can use UDP. FNRDP now keeps the TCP desktop usable while trying UDP in the background, and switches graphics after the authenticated tunnel and server Soft-Sync exchange succeed. The existing TCP connection is retained during this handover.

There are **three failed availability attempts total per TCP connection**, including the initial attempt. Failed handshakes are followed by waits of five and ten seconds before the remaining attempts; each client handshake has a three-second deadline. After failure three, no more probes are made on that connection, even if UDP later becomes available. A manual or automatic reconnect creates a new budget. The old time-based forced-TCP reconnect guard is replaced by this explicit budget.

The final Initiate Multitransport response remains pending during the attempts. Sending `E_ABORT` after the first attempt made Windows accept a later UDP tunnel without moving graphics onto it. The client now sends success only after verification, or final failure after all three attempts. Windows can display the TCP desktop while this is pending. The FNRDP host's public I/O adapter releases the system FreeRDP backend's internal bootstrap wait locally, allowing TCP activation to continue, then handles the actual client response without activating the desktop twice. This internal bootstrap packet is never sent on the network and does not change account authentication. Pending host UDP listeners/routes remain available for at most 60 seconds; a final client failure removes the offer. TLS pinning and full cookie verification remain mandatory, and retained cookie copies are erased when discarded.

This uses the existing [RDP Soft-Sync mechanism](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpedyc/61849668-de21-4668-8478-3f3c10c6c992). Native reliable UDP still uses version 2. Legacy SYN routing still requires one unambiguous pending offer; ambiguous simultaneous offers retain TCP. RDPEUDP2/version 3 and FEC reconstruction are not added here.

| Test | Result |
| --- | --- |
| Simulated Wi-Fi interruption, installed FNRDP to Windows 10 | **Pass.** Both transports were interrupted at 12:55:41. TCP became available at 12:55:46; UDP remained blocked until 12:56:03. The first two UDP attempts failed, the third succeeded, and Windows event 135 confirmed UDP at 12:56:04. No password prompt or additional TCP reconnect was required for the upgrade. |
| Same interruption, installed FNRDP to FNRDP Host | **Pass.** The original TLS desktop resumed over TCP, then AVC444v2 moved to authenticated UDP at 12:56:04 on the third attempt. No additional sign-in or desktop restart. |
| TCP connection continuity | **Pass.** At 12:55:56 while UDP was blocked, and 12:56:21 after handover, Windows retained client port `37770`, PID `3839759`, FD `38`; native FNRDP retained port `33486`, PID `3839879`, FD `41`. The [socket evidence](docs/test-artifacts/host-udp-background-2026-10-18/wifi-recovery.txt) records both snapshots. The initial full interruption did require normal TCP recovery; the subsequent UDP upgrade did not. |
| Three failed attempts, both installed clients | **Pass.** A longer interruption restored TCP after five seconds but kept UDP blocked for 35 seconds. Both clients recorded exactly three failed attempts, remained on TCP after UDP was unblocked, and started a fresh budget only at the next connection reset. The [longer-outage evidence](docs/test-artifacts/host-udp-background-2026-10-18/three-failures.txt) shows unchanged TCP connections after unblocking. |
| Desktop and input | **Pass.** The original Linux fixture and Windows Notepad contents survived. After handover, native input raised the existing fixture's click count to nine; Windows accepted new text into the existing Notepad window. These are synthetic keyboard/pointer checks. |
| Windows 10 mstsc regression | **Pass.** The updated host accepted ordinary TLS/PAM sign-in. A separate 13:00:10-13:00:20 TCP/UDP interruption resumed with the standard reconnect proof at 13:00:20 and returned to UDP graphics at 13:00:22 without another password entry. This checks compatibility, not a new three-probe implementation in Microsoft's client. |
| Build and regression checks | **Pass.** 140 Rust unit tests, two integration tests, strict all-target Clippy, Release `make fakeroot`, and packaged CTest. Eight environment-dependent tests remain opt-in. New checks cover the three-attempt budget and the bounded local bootstrap packet/parser with both MCS length encodings. |

Both Linux VMs received identical final staged/installed binaries: client SHA-256 `51b1b71e9b919946471a3c18d822dd2145e341d5544cad3c404afc0bd7e1dae0`, host `9c4fb378d80fada36cc710b943264ee0f61aa935fcb8960033d320beaf3172b3`. Application changes are Rust only, with no new dependencies, C++, PAM hooks or Windows companion. Temporary network filters were removed, sessions remain connected, and KTorrent remains running.

These are **packet-level simulations of Wi-Fi interruptions on wired VMs**, not physical Wi-Fi roaming measurements. WAN jitter/loss, GPU performance and Windows 11 remain outside this retest. A complete loss of the TCP connection still needs normal authenticated recovery; only the later TCP-to-UDP handover is performed without another reconnect.

![Installed FNRDP connected to Windows 10 after background UDP handover](docs/images/host-udp-background-2026-10-18/udp-background-windows-final-udp.png)

![Installed native TLS desktop after background UDP handover](docs/images/host-udp-background-2026-10-18/udp-background-native-final-udp.png)

![Installed native client stays on TCP after three failed UDP attempts](docs/images/host-udp-background-2026-10-18/udp-background-native-three-failures.png)

Machine-readable evidence: [background UDP results](docs/host-udp-background-2026-10-18.json).

## Restore UDP after reconnection - 2026-10-18

Version remains **2026.10-3**. This follow-up supersedes the TCP-only native recovery described in the earlier TLS checkpoint. FNRDP now negotiates a fresh encrypted UDP tunnel after network reconnection. Authentication and control still use TCP; the graphics channel moves to UDP only after tunnel verification and channel synchronization succeed. AVC444 remains available on TCP when UDP cannot be used.

The client previously removed its transport hooks and explicitly disabled UDP before calling FreeRDP's automatic reconnect. FreeRDP skips `PreConnect` during in-place recovery, so the hooks never returned. The client now uses the public per-attempt `RetryDialog` callback to remove old hooks and install fresh ones before every connection attempt, preserving the system retry limits and delay. Old cookie/request state, DVC IDs, migration flags and tunnel workers cannot leak into a new connection. Each UDP tunnel still pins its TLS key to the accepted TCP certificate and binds to the new connection's request and cookie.

A failed UDP handshake leaves the recovered desktop on TCP. An established UDP path that fails gets a fresh negotiation during recovery; another UDP transport fault within 60 seconds of that recovery makes the next connection use TCP to avoid a reconnect loop. A later independent reconnect can try UDP again. The old process-wide 60-second UDP suppression was removed: one connection cannot suppress UDP on another. TCP fallback is retained for that live connection; restoring network availability alone does not migrate it back without a subsequent reconnect.

| Test | Result |
| --- | --- |
| FNRDP to Windows 10 | **Pass twice**, including the installed build. A TCP reset and 15-second TCP/UDP blackhole recovered without another password prompt and returned to `TCP + UDP (TLS)` with Extended NLA. Installed outage: 11:55:56-11:56:11 local. |
| FNRDP to FNRDP Host | **Pass twice**, including both updated installed binaries. TLS recovery resumed the same desktop without another password entry, recreated the pinned UDP tunnel and migrated AVC444v2 back to UDP. Installed outage: 11:56:01-11:56:16; UDP graphics confirmed in the host log at 11:56:25. |
| Windows 10 mstsc to FNRDP Host | **Pass.** Installed host outage: 11:56:46-11:57:01. The standard TLS reconnect proof was accepted at 11:57:04; UDP graphics resumed at 11:57:05 without password input after the outage. |
| UDP-only failure | **Pass** against Windows 10 and FNRDP Host. Real packet filters blocked UDP while TCP remained available. The desktop recovered on TCP and still accepted keyboard/pointer input. The final installed native run blocked UDP from 11:57:30-11:58:15, dropped 364 client datagrams and retained AVC444v2 on TCP. |
| TCP fallback back to UDP | **Pass.** After removing the UDP block, a new TCP reset at 11:59:12 recovered the installed native client to the same desktop; authenticated UDP graphics resumed at 11:59:17. No password prompt. |
| Applications and input | **Pass.** The original `sy` and `fnrdptls` QML fixture processes survived all drops and service installation. Final input changed both text fields and raised their click counts to 11 and 8. These are synthetic input checks, not physical-device feel measurements. |
| Regression checks | **Pass.** 138 Rust unit tests, two integration tests, strict Clippy across all targets, Release `make fakeroot`, and packaged CTest. The new test exercises real FreeRDP contexts, repeated hook removal/reattachment, stale-route clearing, disabled UDP advertising on fallback and isolation between simultaneous connections. |

The same complete package was installed on both Linux VMs. Tested clients were restarted from `/usr/bin/fnrdp`. Installing/restarting the host intentionally revoked previous cookies; the initial Windows TLS sign-in after installation used the normal password once, before the recovery tests. All temporary packet filters were removed. Sessions remain connected and KTorrent was left running.

Photos below are actual captures. In the Windows image, the information dialog describes the outer FNRDP connection to Windows 10. The inner mstsc desktop is Linux `sy`; its UDP recovery is independently confirmed in host logs. The native image describes the direct TLS connection to the Linux host.

![Installed native FNRDP after recovery to encrypted UDP](docs/images/host-udp-reconnect-2026-10-18/udp-reconnect-native-final-info.png)

![Installed FNRDP connected to Windows 10 over encrypted UDP after recovery](docs/images/host-udp-reconnect-2026-10-18/udp-reconnect-windows-final-info.png)

![Installed native TCP fallback after a real UDP-only failure](docs/images/host-udp-reconnect-2026-10-18/udp-reconnect-native-installed-fallback.png)

![Windows connection retained on TCP while UDP was blocked](docs/images/host-udp-reconnect-2026-10-18/udp-reconnect-windows-fallback-info.png)

Machine-readable evidence: [UDP recovery results](docs/host-udp-reconnect-2026-10-18.json). This is the existing reliable MS-RDPEUDP version 2/TLS path, not RDPEUDP2/version 3 or FEC reconstruction. No new WAN, GPU, Windows 11 or physical-device performance claims are made.

## Password-free TLS recovery - 2026-10-18

Version remains **2026.10-3**. This follow-up supersedes the password-prompt limitation in the initial TLS checkpoint below. Short transport interruptions now recover the existing authenticated desktop without another password entry in both **Windows 10 mstsc** and **FNRDP**.

The initial TLS implementation sent an RDP reconnect cookie but did not authenticate the returning client with it. mstsc intentionally omitted its password on recovery, so the host displayed the isolated sign-in screen again. The host now verifies the standard ARC response through its protected root account broker. The first login still uses PAM; recovery stores no password or password hash.

The wire exchange follows Microsoft's [automatic reconnection specification](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpbcgr/e729948a-3f4e-4568-9aef-d355e30b5389). The broker generates a random cookie only after the authenticated desktop is ready. For TLS, the client's standard proof is HMAC-MD5 over 32 zero bytes, keyed by that cookie. System OpenSSL performs the calculation and constant-time comparison. Proofs travel inside TLS and are checked against the selected account and original desktop session. A successful proof is consumed once; the resumed connection receives a fresh cookie. Connected sessions refresh their grant before an hour has elapsed.

The recovery window lasts **120 seconds after the host detects the transport ending**. The broker rechecks PAM account policy and the original logind/KWin desktop. It compares metadata of the local account databases, relevant PAM files and the account's physical-takeover marker. It reads no shadow password hashes. Account database changes conservatively revoke all users' recovery grants, including changes to another account; existing connected desktops are not disconnected by that check. A clean RDP user-requested disconnect revokes the latest grant. An abrupt close without that protocol message is treated as link loss, since the server cannot distinguish those cases reliably.

Logout, physical takeover, disabled hosting, policy changes and a host/broker restart cannot be bypassed using the old cookie. Grants exist only in broker memory. An invalid, expired or revoked recovery proof reaches fresh interactive sign-in; it cannot silently become a new login using a client's cached password. Explicit password entry there still uses PAM and was retested successfully. No password-change PAM hook, Windows companion, new network listener, Cargo dependency, C++ implementation or QML change was added by this follow-up.

| Test | Result |
| --- | --- |
| Cookie-only protocol recovery | **Pass.** A Rust TCP proxy broke its authenticated test connection. A new TLS context with an empty password and the standard cookie received real desktop pixels and a fresh authenticated cookie. |
| Windows 10 mstsc | **Pass twice.** TCP reset plus a 15-second TCP/UDP packet blackhole recovered with no password input. Final outage: 11:25:05-11:25:20 local; proof accepted and desktop capture resumed at 11:25:23. The earlier windowed run also passed; the final run used fullscreen mstsc. |
| Native FNRDP GUI | **Pass twice.** TCP reset plus a 15-second TCP/UDP blackhole recovered with no password prompt. Final outage: 11:26:09-11:26:24 local; proof accepted at 11:26:30 and desktop capture resumed at 11:26:32. |
| Existing applications and input | **Pass.** The same QML test processes survived. After the final recovery, Windows-driven input changed the field and click count to 8; native input changed its field and click count to 3. These are synthetic input tests, not a physical-device feel claim. |
| Consumed cookie replay | **Rejected.** Only the isolated sign-in screen was available, with no new authenticated cookie. |
| Explicit client disconnect | **Revoked.** The test sent the user-requested RDP disconnect before closing TLS; its newest cookie could not authenticate afterward. A bare TCP close is deliberately tested separately as a recoverable fault. |
| Revoked cookie plus cached password | **Rejected.** An otherwise valid cached password did not bypass the required interactive sign-in after rejected recovery. |
| Account lock | **Revoked.** The disposable `fnrdptls` account was locked between socket loss and cookie-only recovery, then unlocked. Its original password was preserved. `sy` was not changed and remains on the original test password. |
| Physical takeover boundary | **Revoked.** The existing post-authentication physical-login callback was invoked for the matching test account while its RDP transport was already down. The old cookie was rejected. This tests that callback and disconnected-session gap; a fresh physical greeter login was not performed in this follow-up. |
| Fresh sign-in after revocation | **Pass.** A real mstsc recovery affected by the account database change showed sign-in, accepted the explicitly entered current password, then recovered password-free during the next ordinary outage. |
| Client regression | **Pass.** Updated FNRDP remains connected to Windows 10 with Extended NLA and to the test host with optional NLA. The TLS recovery change is confined to the host's TLS path. |
| Validation | **Pass.** 137 Rust unit tests, two integration tests, strict all-target Clippy, Release `make fakeroot` and packaged CTest. Eight environment-dependent tests are ignored in the ordinary suite; the live ARC and revocation checks ran separately. Staged and installed binary hashes match on both Linux VMs. |

Windows 11 remains pending while its ISO downloads. Host/broker restart, a long outage beyond the recovery window, logout and policy/account changes intentionally require fresh sign-in. A full new device or WAN performance suite was not repeated here. All temporary network-test tables were removed. KTorrent was left running.

The screenshots are actual captures. The Windows image has an outer FNRDP connection to Windows 10 and an inner fullscreen mstsc connection to the Linux host. The native information dialog reports TLS and the TCP transport used after recovery.

![Windows 10 mstsc after password-free TLS recovery](docs/images/host-tls-reconnect-2026-10-18/tls-reconnect-windows-final.png)
![Native FNRDP after password-free TLS recovery](docs/images/host-tls-reconnect-2026-10-18/tls-reconnect-native-final.png)
![Native TLS connection information after recovery](docs/images/host-tls-reconnect-2026-10-18/tls-reconnect-native-info.png)
![Native reconnect UI during the outage](docs/images/host-tls-reconnect-2026-10-18/tls-reconnect-native-final-outage.png)
![Revoked recovery correctly returns to isolated sign-in](docs/images/host-tls-reconnect-2026-10-18/tls-reconnect-revoked-signin.png)

Machine-readable evidence: [TLS reconnect results](docs/host-tls-reconnect-2026-10-18.json).

## TLS + PAM and per-user authentication - 2026-10-18

Version remains **2026.10-3**. The default host authentication is now TLS 1.2 or newer plus PAM with the current Linux account password. There is no NT verifier or enrollment requirement for TLS. No password-change PAM hook was added. The existing physical-takeover account hook remains separate and unchanged.

The enabled `fnrdp-host.service` discovers eligible local desktop accounts and starts independent unprivileged workers. New accounts default to TLS. Eligible accounts currently have UID 1000-59999, a supported account name, an absolute home directory and a login shell other than false/nologin. PAM still applies account and password policy. This is not LDAP/AD discovery. The root discovery process has no network socket and reads preferences through a process running as the selected account.

The **Remote Desktop** KCM selects TLS or NLA for its own user. Explicit choices are saved in that user's `~/.config/FNRDP/fnrdp.conf`, using `[host] authentication=tls|nla` and `enabled=true|false`. Absence of a choice means TLS while system hosting is enabled. Client preference saves preserve newer host settings, and concurrent writes use the existing storage lock. NLA setup/update verifies the current Linux password through PAM and atomically replaces the root-private NT verifier. TLS switching removes that verifier. NLA never silently accepts TLS or legacy RDP; TLS never silently accepts NLA or legacy RDP.

NLA setup/update is available from QML with a password prompt. The existing `com.flufflinux.fnrdp` polkit action still requires administrator authentication and restricts changes to the caller's account. Inactive desktop sessions can now request the same administrator authentication, so an RDP desktop whose physical console is locked can use the KCM. A test instance launched under another user's SSH session was correctly denied; launching the KCM normally through Plasma, authorizing as the administrator, updating the verifier and reconnecting with NLA passed.

Ordinary Windows 10 mstsc can negotiate TLS without sending a password. The host therefore supplies an isolated Rust/QML sign-in screen over the encrypted connection. Rust handles the password; QML receives only the account name, character count and result. Desktop startup, capture and redirected clipboard/devices remain unavailable until PAM succeeds. Before sign-in, bounded graphics and encrypted UDP may carry only that sign-in screen. It expires after three minutes or five submitted attempts. A wrong password clears the entry and permits retry, rather than exposing the desktop. A client that supplies valid credentials directly, including FNRDP, skips this screen.

| Check | Result |
| --- | --- |
| Fresh local user without enrollment | **Pass.** `fnrdptls` was created with the normal Linux account tools. Both ordinary Windows 10 mstsc and FNRDP connected using TLS. No `.sam` or user FNRDP configuration existed for that account. |
| Clean Windows 10 connection | **Pass.** A normal mstsc process, no Windows companion, no password blob in the test profile and no saved credential for the IP target reached the isolated TLS sign-in screen and then the Plasma desktop. |
| Password changed through Windows | **Pass.** Standard Linux `passwd`, operated inside the mstsc desktop, changed `sy` at 10:06:18 local. The old password was rejected at 10:08; the new password connected at 10:09. FNRDP also connected with that password. |
| Password changed through FNRDP | **Pass.** `passwd` operated in the native FNRDP desktop changed `sy` at 10:11:15. A fresh mstsc connection accepted it at 10:12:15; a fresh native connection accepted it at 10:13:03. No enrollment/update command was run for either change. |
| Original password restored | **Pass.** `sy` was restored to the original test password at 10:13:27. Native FNRDP and Windows mstsc both connected afterward. Final installed-host mstsc sign-in also passed at 10:26:38. |
| Per-user isolation | **Pass.** `sy` used TLS while `fnrdpqa` simultaneously used NLA on the same public port. Updating the latter through the actual KCM left `sy` on TLS. |
| Installed build | **Pass.** The same client/host binaries were installed on `.93` and `.24`. Updated FNRDP connected to Windows 10 using Extended NLA, and to the new host using TLS and NLA. |
| Authentication rejection | **Pass.** Separate opted-in live TLS and NLA tests rejected wrong credentials and prohibited security modes. A TLS sign-in picture alone does not count as success: tests require an authenticated logon cookie and real desktop pixels. |
| Build checks | **Pass.** 133 Rust unit tests, two integration tests, strict all-target Clippy, Release `make fakeroot` and packaged CTest. Seven environment-dependent tests are excluded from the ordinary suite; live checks ran separately. |
| Windows 11 | **Pending.** No Windows 11 VM was available for this run. |

Remaining authentication limits:

- NLA is optional and explicitly enrolled. Changing the Linux password elsewhere still requires **Update NLA Password** in the KCM; TLS avoids that synchronization problem entirely.
- The initial short-outage password-prompt limitation is superseded by the verified ARC recovery follow-up above. A host/broker restart, expired grant or revoked session still requires fresh sign-in.
- These password changes used Linux `passwd` within the remote desktop. Windows' built-in RDP password-change UI, expired-password handling and multi-step PAM/MFA are not implemented by this follow-up.
- The initial routing hint must select the account. The isolated sign-in screen currently cannot switch to another username. Unknown/ambiguous or missing username hints retain the router's existing limitations.
- Physical scancode sign-in supports the listed common layouts through system libxkbcommon; unknown layouts fall back to US. Unicode input is supported. Broad IME, accessibility, very small desktop and locale coverage still needs work.
- FreeRDP emitted nonfatal Client Info/finalization warnings on the TLS mstsc reconnect, and a microphone-channel initialization diagnostic. Desktop sign-in, graphics and input succeeded. This run does not establish that every redirected device was retested under TLS; earlier device results are separate.

Implementation is Rust/QML plus the existing minimal Qt entry/marshaling glue. Cargo remains free of third-party dependencies; sign-in key mapping uses system libxkbcommon and account switching uses system util-linux `setpriv`.

Screenshots are real captures. In the Windows photos, the outer FNRDP bar connects to the Windows VM; the inner mstsc window connects from Windows to FNRDP Host using TLS.

![Windows 10 clean TLS sign-in](docs/images/host-tls-pam-2026-10-18/tls-windows-signin.png)
![Windows 10 connected to sy with TLS selected](docs/images/host-tls-pam-2026-10-18/tls-windows-final-settings.png)
![Password changed through Windows](docs/images/host-tls-pam-2026-10-18/tls-password-changed-windows.png)
![Old password rejected after change](docs/images/host-tls-pam-2026-10-18/tls-old-password-rejected.png)
![Password changed through native FNRDP](docs/images/host-tls-pam-2026-10-18/tls-password-changed-native.png)
![Native client connection information confirms TLS](docs/images/host-tls-pam-2026-10-18/tls-native-final-info.png)
![Optional NLA password prompt](docs/images/host-tls-pam-2026-10-18/tls-nla-password-dialog.png)
![NLA updated successfully through the KCM](docs/images/host-tls-pam-2026-10-18/tls-nla-ui-updated.png)

Machine-readable results and installed hashes: [TLS/PAM results](docs/host-tls-pam-2026-10-18.json).

## Enhanced-first graphics recovery - 2026-10-18

The current follow-up enables enhanced graphics and reliable encrypted UDP by default, with compatibility fallbacks. Version remains **2026.10-3**. `FNRDP_HOST_GRAPHICS=nscodec` and `FNRDP_UDP=0` remain diagnostic overrides. The initial opt-in results in the next section are historical and are superseded by this follow-up.

The host chooses an advertised AVC444v2, AVC444 or AVC420 format. If encoding cannot initialize, it uses uncompressed RDPGFX; a client without the graphics pipeline uses NSCodec. An encoder failure first tries the system FreeRDP encoder. Missing frame acknowledgements trigger bounded codec fallback after five seconds: AVC444v2, AVC444, AVC420, then uncompressed. If even uncompressed makes no acknowledged progress, the host ends that transport so the client's authenticated recovery can run. A client's explicit suspended-ACK mode is respected.

The mstsc black screen was an **FNRDP initialization-order bug**. The host sent legacy NSCodec pixels before the new RDPGFX channel had sent ResetGraphics. A reconnecting mstsc retained graphics state and reported decoder Event 1404. Negotiating enhanced graphics before sending pixels restored the already affected mstsc process. Graphics handover in the installed native and mstsc runs occurred within roughly one second of desktop capture becoming ready, rather than the earlier intermittent 30-40 second handover. Account login and desktop startup are separate from that measurement.

Windows-host UDP needed several interoperability corrections. FNRDP no longer advertises `TRANSPORTTYPE_UDP_PREFERRED`, because that flag also promises static-channel tunneling that the system FreeRDP manager does not implement. Clipboard, drives and ordinary resource channels stay on TCP while graphics use UDP. Empty application DATA is no longer manufactured as a keepalive. The transport uses ACK keepalives and the protocol's 65-second idle allowance instead of treating five seconds of an unchanged desktop as failure. Active unacknowledged data still has a bounded retransmission deadline. Congestion notifications now receive the required CWR response, and selective ACKs cannot advance the sender beyond a missing packet's receive window. Reused DVC IDs follow the transport of their latest CREATE request, rather than inheriting an earlier failed channel's UDP route.

Protocol references: Microsoft's [UDP keepalive rules](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpeudp/), [static-channel tunneling initialization](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpedyc/59890392-334d-499b-84a7-b82b32d98d90), and [DVC initialization and ID reuse](https://learn.microsoft.com/mt-mt/openspecs/windows_protocols/ms-rdpedyc/45fb963f-df7a-4dbb-b140-00d6f161b796).

A separate restart race also reproduced with UDP disabled. An immediate fresh logon could enter Windows' temporary session arbitration, lose resource initialization and later end with reason 12. The client now waits one second after fully cleaning up the previous transport before a requested fresh restart. Repeated Windows Restart session checks then retained the original desktop, clipboard and display-control channels without another password prompt. This is separate from correcting reused DVC routing.

Measured checks:

| Check | Result |
| --- | --- |
| Native FNRDP to Windows 10 | A 75-second live probe retained enhanced UDP and a visible decoded desktop. The installed GUI also remained on pinned TLS UDP and Extended NLA before fault injection. |
| Native FNRDP to FNRDP Host | A separate 75-second probe passed with package defaults and no opt-in variables. |
| Active UDP failure | A real 12-second UDP-only drop began at 04:34:56 UTC. The host detected failed retransmission at 04:35:01; NLA/PAM reopened the same desktop at 04:35:02 and AVC444v2 over TCP was ready at 04:35:03. No new password prompt. |
| UDP unavailable at startup | Passed automatically over TCP: 32.60 decoded FPS, 48.16 ms p95 frame gap, with `UDP_GRAPHICS_ACTIVE=false`. |
| Client without RDPGFX | The corrected test explicitly disables the capability, rather than merely omitting `/gfx`. NSCodec passed at 14.27 decoded FPS, with `UDP_GRAPHICS_ACTIVE=false`; input markers changed correctly. |
| Normal enhanced motion | 31.53 decoded FPS, 51.17 ms p95 frame gap, with `UDP_GRAPHICS_ACTIVE=true`. Idle key-to-decoded-image samples were 51.0-63.8 ms. These software-only VM samples do not establish a speed gain over the earlier optimized AVC implementation. |
| Native windowed resize | Passed at 1350 x 900 and 1500 x 975, including the fractional-scale width/color packing case. Fullscreen used 2048 x 1152. |
| Native clipboard | Unicode text passed both directions with the actual host Klipper, including after resize and transport recovery. |
| Windows clipboard after restart | Unicode crossed FNRDP, Windows and ordinary mstsc into the nested host's Klipper, and returned in the reverse direction. Both actual values matched; no Windows companion was installed. |
| Windows restart and nested desktop | Repeated password-free restarts passed with the one-second detach interval. The nested mstsc desktop remained visible; a real pointer click incremented its test counter from 5 to 6 and Unicode keyboard text arrived. |
| Build validation | 130 Rust unit tests, two integration tests, strict all-target Clippy, Release `make fakeroot` and packaged CTest passed. Seven live/environment-dependent tests are ignored in the ordinary suite. Application changes are Rust only, with no added C++, Python or Cargo dependency. |

The full results and exact package/binary hashes are in [enhanced graphics results](docs/host-enhanced-graphics-2026-10-18.json). Both VMs received the same final Release package. Service protections remain enabled, the disposable graphics user was stopped, and UDP fault filters were removed.

![Final native windowed connection with NLA and encrypted UDP](docs/images/host-enhanced-2026-10-18/final-native-udp-info.png)

![Final Windows connection with Extended NLA and encrypted UDP](docs/images/host-enhanced-2026-10-18/final-windows-udp-info.png)

![Windows automatically recovered over TCP after the controlled UDP outage](docs/images/host-enhanced-2026-10-18/final-windows-tcp-info.png)

![Live resize to 1500 x 975 with enhanced graphics retained](docs/images/host-enhanced-2026-10-18/native-1500x975.png)

GPU encoding/decoding and zero-copy capture, the newer RDPEUDP2 packet format, FEC reconstruction and lossy DTLS are still unfinished. The tested enhanced path is software H.264 with reliable MS-RDPEUDP version 2 and TLS 1.2. WAN/loss performance and physical input feel are not established by these LAN VM tests. Earlier device and large-file results below remain historical rather than fresh claims from this graphics follow-up.

## Initial graphics implementation - 2026-10-18 (historical)

The following describes the earlier opt-in build, before the enhanced-first recovery fixes above. Its default settings and remaining-issue list do not describe the current follow-up.

**Rollout status: experimental and opt-in.** The installed host default remains NSCodec over TCP. Set `Environment=FNRDP_HOST_GRAPHICS=auto` in an account's host service override to test H.264, and add `Environment=FNRDP_UDP=1` to test UDP. Launch the native client with `FNRDP_UDP=1 fnrdp` for native UDP tests. The main remaining regressions are mstsc's automatic recovery of a graphics session and native UDP against the Windows host. Fresh graphics connections work; this is not a claim of completed production graphics/UDP support.

The host now implements RDPGFX surfaces and H.264 AVC444v2, AVC444 and AVC420 through the system FreeRDP public server API. It selects a supported format from the client's advertised capabilities. The production client now explicitly offers both AVC444 and AVC420; plain `/gfx` left AVC disabled in the system library. Uncompressed RDPGFX and NSCodec remain compatibility paths. The selected H.264 format remains fixed for a session. Hardware acceleration, automatic motion-based codec switching and game-streaming performance are not claimed.

Low-delay system FFmpeg/libx264 encoding uses the ultrafast/zerolatency preset, two threads and two references for alternating AVC444 luma/auxiliary pictures. Only two frames may remain unacknowledged. Capture avoids an extra full-frame copy for a single monitor; native frame publication coalesces decoded bitmap tiles using FreeRDP's public update lock. Initial bitmap traffic yields briefly to graphics negotiation. Resize deletes/recreates surfaces and the encoder. AVC444v2 packs against a **32-pixel aligned width**, with padded edge pixels and visible bounds in the surface metadata. A real colored-desktop fixture caught chroma corruption that simple neutral-color and frame-rate tests missed; the direct encode/decode regression now checks both that fixture and moving rectangles at fractional-scale desktop sizes.

Reliable encrypted UDP uses port 3389 alongside TCP. This is **MS-RDPEUDP protocol version 2 with TLS 1.2**, not the newer MS-RDPEUDP2/version 3 packet format. The implementation includes ordered delivery, selective ACKs, bounded queues, congestion backoff and retransmission. It ignores parity packets and requests retransmission of missing source data; FEC reconstruction and lossy DTLS are unfinished. The client pins the UDP TLS key to its accepted TCP certificate. A one-use security cookie and request ID bind the tunnel to an already authenticated NLA/PAM session. The sandboxed shared router carries encrypted datagrams to the account's loopback worker; public route files contain only a hash and port, never the cookie.

Graphics migrate only after the initial TCP graphics frames have been acknowledged. Authentication and the host's ordinary resource channels remain on TCP. Blocked UDP setup keeps TCP; native lost-tunnel tests passed authenticated, password-free reconnection over TCP. Native connection information reports the actual transport. UDP requires `FNRDP_UDP=1` in either role. Normal native client connections use TCP; they now explicitly advertise AVC444/AVC420 for servers that support it. Legacy hashless UDP SYNs can be routed only when exactly one fresh authenticated offer is pending; ambiguous simultaneous offers use TCP.

The software-only motion target is `tests/live/GraphicsMotion.qml`. The baseline installed Release delivered **12.53 decoded FPS**, with a **97.02 ms** 95th-percentile frame gap. Earlier optimized samples delivered **31.79 FPS over TCP** and **33.33-35.13 FPS over UDP**. Final probes delivered **32.66 FPS over TCP** and **34.86 FPS over UDP**, with **48.03 ms** and **46.48 ms** 95th-percentile frame gaps respectively. The installed UDP run verified an active pinned TLS tunnel and zero retransmitted datagrams. Its idle key-to-decoded-image samples were **41.6-62.6 ms**; motion samples were **63.3-150.3 ms**. This does not establish a lower heavy-animation median than the baseline. Real Qt software-rendered native windows delivered about **20-22 FPS** at 1350 x 900; mstsc sustained roughly **29-31 FPS** at 1280 x 800. Decoder-only FPS is not the final on-screen presentation rate. These are synthetic LAN VM measurements, not physical input feel or a gaming latency claim. The host VM has two vCPUs, several software-rendered desktops and no DRM render node. Raw sample values and implementation limits are in [the graphics results](docs/host-graphics-2026-10-18.json).

| Graphics check | Current result |
| --- | --- |
| Native FNRDP to FNRDP Host | AVC444v2 over TCP passes; explicit UDP mode also passes with TLS certificate pinning and NLA. |
| Ordinary Windows mstsc to FNRDP Host | AVC444v2 and reliable encrypted UDP pass. Windows Event 1103 confirms multitransport; no companion is installed. |
| FNRDP to Windows 10 | H.264 graphics, Extended NLA, input and display control work over TCP. Experimental UDP binds successfully but drops after about 8-30 seconds and recovers over TCP. This is an unresolved FNRDP transport compatibility issue, not a Windows feature limitation. Client UDP therefore stays opt-in. |
| Windowed/fullscreen resize | Native live resize passed at 1350 x 900, 1500 x 975 and 2048 x 1152. Color packing was checked at non-multiple-of-32 widths. |
| Clipboard with graphics active | Unicode text passed both directions with native FNRDP and the host's Klipper. Earlier large-file, image, HTML, audio and printer results are retained below; they were not all repeated here. |
| Active UDP blackhole | A real 12-second UDP-only filter started at 23:43:29 UTC. The original session ended at 23:43:35 and NLA/PAM reopened the same desktop at 23:43:36 without another password prompt. No test filters remain. |
| UDP blocked before connection | The initial UDP setup failed while TCP stayed usable. First desktop image arrived at 02:44:38 local during the 02:44:31-02:44:43 filter. |
| Cold native graphics handover | Partial. Initial bitmap image arrives in roughly 1-3 seconds, but the native client's DVC/GFX migration sometimes takes 30-40 seconds on the busy software-only VMs. Ordinary mstsc negotiated and migrated in about one second in the recorded run. |
| Codec compatibility paths | AVC420 passed a live UDP motion probe. AVC444v1 and uncompressed selection have automated coverage; separate fresh-session interoperability runs for those modes and the classic bitmap-only path are still needed. |
| Graphics recovery after full host service restart | **Fails with nested mstsc:** authentication, capture and graphics ACKs resume, but the client can remain black. Windows records decoder Event 1404. It reproduced over TCP as well as UDP. Fresh mstsc processes render correctly. Surface/encoder reset, a legacy-codec retry and an uncompressed retry did not cure the already affected mstsc process; those unsuccessful fallbacks are not shipped. Root cause remains unresolved FNRDP/mstsc interoperability, not an asserted Windows limitation. Host graphics therefore stays opt-in. |
| Installed default recovery | Pass. A fresh NSCodec/TCP mstsc session reconnected after the final service upgrade: NLA/PAM accepted at 03:17:06 local, first image at 03:17:09, and the motion fixture was visibly drawing afterward. |
| Automated/build checks | 126 Rust unit tests and two integration tests passed; six environment-dependent tests were ignored in the ordinary suite. The opted-in live graphics probe passed separately. Strict Clippy, CTest and Release `make fakeroot` passed. New application logic is Rust and the connection-info change is QML; no C++ or Cargo dependency was added. |

Protocol review also caught an invalid frame timestamp: elapsed milliseconds had been placed in a field that requires packed UTC hours, minutes, seconds and milliseconds. The implementation now packs those components and tests their boundaries and midnight rollover. Frame identifiers start from a time-derived base rather than repeating from 1 after each worker restart. This corrected a protocol defect but did **not** resolve the mstsc recovery black screen. See Microsoft's [START_FRAME definition](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpegfx/9849fa1a-f896-4abe-9fd4-b7761f56b42c).

![Native connection information with NLA and encrypted UDP](docs/images/host-graphics-2026-10-18/native-udp-info.png)

![Native windowed graphics at 1500 x 975](docs/images/host-graphics-2026-10-18/native-windowed.png)

![Ordinary Windows mstsc running the motion fixture through FNRDP Host](docs/images/host-graphics-2026-10-18/windows-avc444-udp.png)

![Default NSCodec session visibly recovered after a host service restart](docs/images/host-graphics-2026-10-18/windows-default-recovery.png)

![Unresolved mstsc graphics recovery black screen](docs/images/host-graphics-2026-10-18/windows-graphics-recovery-failure.png)

Final installed state: both Linux VMs have the same Release binaries and version 2026.10-3. Windows remains connected as `sy` using the default NSCodec/TCP path, while the dev VM's native FNRDP remains connected as `fnrdpqa` with that test account's temporary H.264/UDP override. Connection information confirms NLA and `TCP + UDP (TLS)`; Unicode text passed both ways again on the installed build. The disposable motion-test service and desktop were stopped, all UDP fault-injection filters were removed, and the existing service security overrides (`NoNewPrivileges=yes`, `ProtectHome=read-only`) remain in place. Other enrolled accounts retain the package defaults.

![Final simultaneous Windows sy and native fnrdpqa connections, with encrypted UDP shown](docs/images/host-graphics-2026-10-18/final-native-udp-connected.png)

Remaining graphics work includes GPU encoding/decoding and zero-copy capture, broader high-DPI/physical multi-monitor coverage, WAN/loss performance, RDPEUDP2 and lossy/FEC support. Game rendering on virtual outputs is a later task. Earlier large-file, printer, audio-signal and physical-login results below are retained as earlier evidence, not presented as fresh graphics-release retests.

## Session recovery follow-up - 2026-10-18

The nested mstsc protocol error was an **FNRDP Host bug**. Its shared FreeRDP update object still contained client send handlers for Refresh Rect and Suppress Output. When mstsc paused drawing during minimize or loss of its outer Windows desktop connection, the host reflected a client-only packet back to mstsc. Windows recorded Event 1031, invalid packet format, and disconnect reason 3334. Rust host handlers now consume those requests, pause only graphics, and force a complete repaint on resume or refresh. A cached static frame can be repainted without waiting for new capture damage. The callback pattern follows the matching [FreeRDP server sample](https://github.com/FreeRDP/FreeRDP/blob/3.32.2/server/Sample/sfreerdp.c).

A second host omission prevented ordinary mstsc from automatically reconnecting after a real transport loss: no completed-logon notification or reconnect cookie was sent. The initial NLA-only fix used FreeRDP's public SaveSessionInfo callback for those notifications and still required NLA/PAM on every connection. The later TLS recovery implementation above supersedes that authentication limitation with scoped, verified ARC proofs. No Windows helper or extra listener is used. Mouse button packets now apply their supplied position even without a preceding motion packet.

| Recovery test | Result |
| --- | --- |
| Nested Windows mstsc minimize/restore | Pass. Host logs graphics pause/resume and a full repaint; no protocol error. |
| Outer FNRDP-to-Windows restart/disconnect | Inner mstsc remained connected to the same host worker and existing desktop. A rapid fresh outer Windows login also hit Windows' separate "connections in use" screen; reopening the outer connection after it cleared recovered the still-running inner session. |
| Silent 10-second packet drop | Windows session resumed after connectivity returned. Only TCP/3389 between the test peers was filtered; SSH was unaffected. |
| Silent 40-second packet drop | Native FNRDP recovered automatically with the same applications. The host timed out the old transport after about 30 seconds. Desktop capture restarted about 10 seconds after the filter was removed. |
| TCP reset followed by 20 seconds offline | Ordinary mstsc and FNRDP both retried and reconnected without another password prompt. Final Release clients were tested simultaneously: filter removed at 00:08:43; native desktop returned at 00:08:44 and Windows at 00:08:49. |
| Desktop/application continuity | The same QML fixtures and existing Konsole processes survived transport reconnections and worker restarts. Keyboard entry and pointer clicks passed. Native windowed live resize also passed at 1500 x 1050. |
| Resources after reconnect | Clipboard text passed both ways with ordinary mstsc and native FNRDP. Redirected-drive writes/readback were verified at the actual client files. Printer queues, microphone and display-control channels reopened; physical devices and new print jobs were not retested in this follow-up. |
| Intentional endings | Manual FNRDP disconnect stayed disconnected and restored its launcher. The trusted takeover signal delivered server reason 5 to mstsc, which stayed disconnected; the other account continued. This exercises the takeover termination path, not a new physical-password-login test. |
| Authentication boundaries | Correct NLA connection passed, followed by rejection of wrong password, wrong account, TLS-only and legacy-only connections. |

Validation: **111 Rust unit tests, two integration tests, strict all-target Clippy, Release make fakeroot and packaged CTest pass**. Five environment-dependent tests are excluded from the ordinary suite; the new live pause/refresh/repaint test passed three cycles against the installed Release host. Version remains **2026.10-3** and polkit remains `com.flufflinux.fnrdp`. Application changes are Rust, with a disposable QML test window and no new dependencies.

Recovery is bounded by each client's retry policy and TCP timeout. It is not instantaneous, especially during silent packet loss. In-progress file copies are not resumable at a byte offset and may need to be repeated. Physical-login, large-file, HTML/image, audio-signal and printer-output results in later sections remain their earlier measured results, rather than fresh claims for this follow-up. FreeRDP still logs unused mstsc client-info bytes and clipboard temporary-directory warnings; they did not prevent recovery, but remain compatibility cleanup work.

![Ordinary mstsc retrying while the host network is unavailable](docs/images/host-recovery-2026-10-18/windows-retrying.png)

![Native FNRDP recovered its existing desktop](docs/images/host-recovery-2026-10-18/native-recovered.png)

![Windows mstsc recovered its existing desktop](docs/images/host-recovery-2026-10-18/windows-recovered.png)

See [recovery results](docs/host-recovery-2026-10-18.json) and the live protocol test in `src/host/tests.rs`. Other unfinished host work remains listed below, including authentication/password-change integration, peripheral coverage, graphics acceleration, deployment/security hardening and broad update testing.

## Large-file clipboard and native filesystem follow-up

The **512 MiB clipboard file limit and 1 GiB staging-cache ceiling are removed**. Incoming files stream in 1 MiB chunks into the account's private state directory on disk, rather than its RAM-backed runtime directory. Available disk capacity, with 64 MiB headroom, is checked before accepting a list. Sizes and stream offsets remain 64-bit. Both peers advertise the standard [huge-file clipboard capability](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpeclip/7718c8c9-798d-4788-bb75-64afdc913869).

Real clipboard copies transferred **5368709243 bytes (5 GiB + 123 bytes)** in all four host directions: Windows 10 mstsc to/from FNRDP Host and FNRDP to/from FNRDP Host. Every full-file SHA-256 matched. Upload fixture: `8070d01776364dcb7836833b7cf54cdaa517bc4f1ea1d1f61d947df8572dfea3`. A distinctly named file modified on the host matched `5ed5f6a19c3905a85910984779f4a4d489ae94cc215e538715f594bbc8be030d` at both clients. Native host-to-client copying took 47.914 seconds. Every byte, including zero-filled regions, crossed the clipboard channel; only fixture creation used sparse allocation. No Windows companion is included or required.

Clipboard locking now works in both directions. The host must lock **before** requesting descriptors: FreeRDP associates the descriptor snapshot with its current lock ID. Locking afterward produced an empty native snapshot. Outgoing locked generations retain open handles until unlock. Failed/cancelled incoming partials are removed; completed caches live until session destruction, and dead-process caches are reclaimed on the next session. A stalled content request times out after 60 seconds. Pinned handles survive source rename/delete; immutable snapshots of files being edited are not claimed.

Native redirected folders negotiate a Rust POSIX extension over the existing authenticated RDPDR device-control channel. It wraps the system FreeRDP drive plugin through its public device-service ABI. Standard operations stay in the system plugin; syncing a pinned inode supplies the missing durable flush. No private FreeRDP structure layout, extra listener, runtime C/C++ shim or Cargo dependency was added. ABI fields are checked against system headers at build time.

The final Release native pair passed mounted-filesystem tests for 5 GiB size, reads/writes around 4 GiB, sparse zero reads, truncate shrink/grow, durable fsync, replacement rename, deletion, directories, full rwx modes, hard-link identity/link counts, relative symlinks/readlink, binary extended attributes, POSIX ACL **storage round trip**, current-owner/group mapping, nanosecond timestamps and cross-process byte-range lock contention/query/unlock. Blocking lock retries allow other FUSE requests to run. ACL storage does not establish arbitrary remote identity enforcement: operations run as the client account that shared the folder. Native metadata paths reject traversal and links resolving outside that share; absolute/escaping symlink creation is rejected.

Windows mstsc uses standard MS-RDPEFS. Its path does not expose Unix ownership/ACL/xattr APIs or symlink/hard-link creation. Windows has no standard GETLK query equivalent; full POSIX/NTFS parity is not claimed. Special files, NTFS alternate streams and complete platform-specific metadata remain unsupported. Directory replies remain bounded to 100000 entries/16 MiB, and names must fit the destination filesystem.

The 2026.10-6 follow-up removes fixed clipboard file-count, descriptor-byte, staging-entry, pinned-handle and retained-selection caps in both client and host. Incoming host selections publish metadata before streaming contents on demand. Relative paths remain validated, and protocol integer ranges and available system resources still apply. Clipboard links are not preserved as links. Print limits are separate and unchanged.

![Native filesystem checks and 5 GiB clipboard hash](docs/images/host-large-files-2026-10-17/native-filesystem.png)

![Windows Explorer received 5 GiB files from FNRDP Host](docs/images/host-large-files-2026-10-17/windows-host-download.png)

Additional client regression tests passed FNRDP-to-Windows-host and Windows-host-to-FNRDP clipboard copies of the same size. The native upload hash was `6b6a2a67aa194bcbd961a187c4685970ba69783080808f08df4501cc3c3a9eeb`; changing the clipboard during that transfer did not invalidate it. The return download matched the upload fixture hash above and took 134.006 seconds. Native nested folders, Unicode names, binary contents and empty directories passed a full clipboard round trip.

Standard Windows byte-range lock contention and unlock passed through ordinary mstsc, alongside the final 5 GiB read/write/truncate, flush and metadata suite. Windows GETLK remains unsupported. The live cancellation check removed a partial transfer after at least 196083712 bytes had arrived. A sparse 30 GiB descriptor was rejected because it exceeded the host's available space; no partial file was left and the session remained connected. The native host process reported 130364 KiB peak resident memory during these checks; filesystem page cache is separate.

Validation: **109 Rust unit tests, two integration tests, strict all-target Clippy, packaged CTest and Release make fakeroot passed**. Four environment-dependent tests remain ignored in the ordinary suite. Version stays **2026.10-3**, and polkit stays `com.flufflinux.fnrdp`.

The final Windows folder upload included a 5 GiB member; all three file hashes matched and its empty subdirectory survived. The reverse host folder paste into ordinary Explorer also preserved both file hashes, the Unicode filename and the empty directory, resolving the previously unverified folder-paste result. See the [machine-readable results](docs/host-large-files-2026-10-17.json) and standalone Rust probes in `tests/live/`.

![Explorer folder paste without a helper](docs/images/host-large-files-2026-10-17/windows-folder-paste.png)

## 2026.10-3 initial printer and filesystem retest

The host now implements bounded device-operation packets in Rust over FreeRDP's secured RDPDR channel. The old server convenience API truncated offsets to 32 bits; it is no longer used for host filesystem operations. Reads, writes and end-of-file changes carry 64-bit offsets/sizes. The system FreeRDP library continues to own RDP, TLS/NLA, virtual-channel framing and the client plugins. No runtime C/C++ protocol implementation was added to FNRDP.

Windows mstsc and native FNRDP both redirected PDF test printers while connected simultaneously as `sy` and `fnrdpqa`. A two-page colour document was printed from the host through each queue. Windows used Microsoft Print To PDF with an explicit output-file port and standard RDP XPS mode; both pages rendered correctly. FNRDP used its existing system FreeRDP/CUPS printer plugin and a disposable Rust PDF test backend; both pages and their text arrived correctly. The dummy backend is a QA fixture and is not packaged. No Windows helper is used.

Redirected printers appear as normal CUPS queues, restricted to their account and root. A native Rust CUPS backend opens the supplied spool input, permanently drops to the enrolled account, and sends the job over its private same-account Unix socket. The root account broker only creates/removes that account's bounded, named queues. Queue leases and service-stop recovery remove stale printers. No unauthenticated localhost print endpoint is exposed. System CUPS and Ghostscript are the additional runtime dependencies; polkit remains `com.flufflinux.fnrdp`.

The final two-copy native print test produced two separate PDFs, each containing both document pages. A job submitted by `sy` to `fnrdpqa`'s queue was rejected with "Not allowed to print." Both PDF pages were rendered and visually checked. Queue listings below show the actual redirected printers inside each remote desktop.

Five-GiB sparse files were created through both clients' redirected filesystems. Markers below and above 4 GiB, tail reads, zero-filled holes, nonzero shrink/grow, timestamps, read-only attributes, replacement rename, deletion and directory cleanup passed. Windows flush also passed. The initial native plugin returned STATUS_NOT_SUPPORTED for flush; the follow-up above now implements and tests durable native flush in Rust.

The initial native POSIX gaps are addressed by the extension described above. Windows-specific semantic gaps remain as listed in the follow-up. The private mount exposes only its owning UID. Directory replies are bounded to 100000 entries and 16 MiB, and names must fit the client's filesystem. These constraints are not KRDP issues.

Full 5368709243-byte downloads passed SHA-256 verification through both clients: native FNRDP took 234.373 seconds and mstsc took 251.137 seconds in concurrent VM tests. Both matched `8070d01776364dcb7836833b7cf54cdaa517bc4f1ea1d1f61d947df8572dfea3`. Sequential reads use at most eight 1 MiB read-ahead buffers with a one-second lifetime; writes, truncation, rename and deletion invalidate them. Client-side changes can remain cached briefly. This is redirected-drive coverage, separate from the clipboard's smaller staging limits.

Full return uploads passed the same hash through both clients: 143.414 seconds to native FNRDP's shared folder and 160.642 seconds to mstsc's Windows drive. All four copies transferred every byte, including zero-filled regions; only fixture creation used sparse allocation. The large full copies were removed afterward to reclaim VM space. Native disconnect removed only its own printer queue and redirected mount; the simultaneous Windows session and its five printers remained active.

The compatibility retest fixed three concrete issues: 32-bit offsets in the former server API, WinPR leaving a stale DOS read-only attribute after restoring POSIX write permission, and mstsc accepting a combined metadata update without applying its timestamps. Metadata updates now verify the requested result and retry a timestamp-only update, with unrelated fields unspecified, only when the first update was ignored. Both clients passed the metadata retest. Automated checks passed 106 Rust unit tests plus two integration tests, with four environment-dependent tests ignored, Clippy with warnings denied and a Release `make fakeroot` build. New application logic is Rust; QML and the existing Qt glue were unchanged.

The [Windows PDF output](docs/test-artifacts/host-printer-filesystem-2026-10-17/windows-output.pdf), [native PDF output](docs/test-artifacts/host-printer-filesystem-2026-10-17/fnrdp-output.pdf), [machine-readable results](docs/host-printer-filesystem-2026-10-17.json) and standalone Rust fixtures under `tests/live/` are saved with this report. Protocol fields follow Microsoft's [MS-RDPEFS set-information specification](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpefs/b5d3104b-0e42-4cf8-9059-e9fe86615e5c).

Printer coverage is PDF dummy queues, two-page A4 document output and the XPS/PostScript conversion paths. The PPD offers A4 and Letter; Letter was not separately printed. Physical printers, vendor drivers, trays, finishing, duplex/colour preference negotiation and all driver-specific formats are not validated. Current conversion selects XPS when advertised, PDF for PDF drivers, PCL XL for named PCL/LaserJet drivers and PostScript otherwise. Queue presence alone is not a claim that an arbitrary legacy driver format works. Print documents are bounded to 512 MiB and copies to 100. System CUPS enumeration can show other accounts' printer names; job submission remains restricted and the cross-account negative test passed. Completely private per-session printer enumeration remains unfinished.

![Windows PDF printer output, page one](docs/images/host-printer-filesystem-2026-10-17/windows-pdf-page1.png)

![FNRDP PDF printer output, page one](docs/images/host-printer-filesystem-2026-10-17/fnrdp-pdf-page1.png)

![Windows mstsc redirected printers](docs/images/host-printer-filesystem-2026-10-17/windows-printers.png)

![Native FNRDP redirected printer](docs/images/host-printer-filesystem-2026-10-17/fnrdp-printers.png)

## Machines and scope

| Machine | Role | Stack |
| --- | --- | --- |
| `mai-pc`, `192.168.0.93` | Development host and client, account `mai` | Plasma/KWin 6.7.5, Qt 6.12, Wayland |
| `FL-GF3196`, `192.168.0.24` | Second host and client, account `sy` | Running Plasma/KWin 6.8.0, Qt 6.12, Wayland |
| `192.168.0.87` | Windows host and client | Windows 10, Microsoft mstsc |

Both Linux machines use FreeRDP 3.32.2 and PipeWire/GStreamer capture. These are FNRDP Host tests, not additional KRDP results. Tests use VMs, including independently addressable compositor outputs. Two physical monitors, real peripherals and physical-device feel have not been tested. VM client captures used Qt software rendering.

## Works

| Feature | Evidence |
| --- | --- |
| System host service and settings | Installed on both Linux VMs. Remote Desktop KCM uses `preferences-system-network-remote`, the KRDP icon. Polkit action and policy are `com.flufflinux.fnrdp` and `com.flufflinux.fnrdp.policy`, verified with pkaction on both VMs. The privileged seat/account helper is enabled by the default package integration. |
| Local-account NLA | Windows 10 and FNRDP authenticate with NLA/CredSSP and NTLM. PAM validates delegated credentials for the enrolled Linux account. Wrong account/password and TLS-only/legacy-only negative tests reject access. |
| Simultaneous independent users | Windows 10's ordinary mstsc connected as `sy` while the dev VM's FNRDP connected as `fnrdpqa`, both through `192.168.0.24:3389`. Both separate Plasma desktops remained usable. A shared Rust seat broker replaces the competing per-account input owners. |
| Account-specific physical takeover | Physical password sign-in as `sy` ended only the Windows RDP session; `fnrdpqa` stayed connected. The inverse passed too: physical `fnrdpqa` sign-in ended only its RDP session while Windows stayed connected as `sy`. The final required PAM hook was retested with `fnrdpqa`: switching VT and entering a wrong password left both sessions active; the correct password ended only `fnrdpqa`. Existing Plasma sessions and their applications survived. |
| One public port and host identity | The unprivileged shared listener routes the initial standard username hint to a per-account worker. The hint grants no access: TLS, NLA and PAM remain end to end in that worker. Enrolled users present the same machine certificate. The global NetBIOS responder is shared as well. |
| Audio playback | Rust RDPSND sends 44.1 kHz stereo 16-bit PCM through system FreeRDP. Native FNRDP playback passed a 440 Hz signal check (RMS 0.17676, spectral correlation 1.00000). Ordinary Windows mstsc playback passed through the Windows control connection (RMS 0.17594, correlation 0.99998). These are measured signal tests, not physical speaker listening tests. |
| Microphone from FNRDP | Rust AUDIN receives the client's PCM microphone stream and exposes a per-user Pulse/PipeWire source. A native FNRDP 880 Hz source reached the host (RMS 0.17676, correlation 1.00000). Remote users have separate audio servers and devices. |
| Microphone from Windows mstsc | After enabling microphone forwarding on the outer connection to Windows and reconnecting ordinary mstsc, an 880 Hz signal reached `sy`'s host microphone (RMS 0.17667, correlation 1.00000). This is a nested digital signal test; physical Windows microphone hardware remains untested. |
| Redirected folders and drives | Standard RDPDR from FNRDP and ordinary mstsc is mounted under that user's private `Client devices` directory by a Rust FUSE helper. Browse, nested reads, writes, create, mkdir, rename, delete and rmdir passed. A 529244-byte WAV round trip matched SHA-256 `56dc8e1d9a880bcac23ff813da4bc6f23b5b2820398a276de843a26cef2613a8` through both clients. No Windows helper is shipped. |
| Device cleanup and browsing | Normal disconnect unmounted the redirected folder and removed that account's audio devices. Recovery removed stale FNRDP audio modules left by killed earlier builds. A bounded two-second directory cache avoids enumerating a Windows directory for every child's metadata; the final deep-folder listing returned 253 lines in 1.17 seconds. Writes invalidate the cache; client-side changes can take up to two seconds to appear. |
| Login after full logout or fresh boot | RDP starts a PAM/logind Plasma session for `sy` when no user compositor exists. A reboot probe connected before any SSH login: service ready at 17:13:02, NLA/PAM accepted at 17:13:04, desktop session opened at 17:13:05, first image at 17:13:07. No autologin policy or PLM fork. |
| Protected physical console during RDP | KWin starts locked on its own VT. The physical seat returns to the login manager before the remote desktop unlocks. The physical greeter and working remote desktop were captured separately. See the VM graphics caveat below. |
| Physical sign-in to the RDP-created desktop | After takeover, entered `sy`'s password using VM-console keyboard input. The screen locker confirmed unlock, the existing Plasma/logind session stayed alive, and the physical desktop was captured at 1280 x 800. |
| Password-free Restart session | Fixed a race where the new TCP connection arrived before the previous peer finished lock-before-restore cleanup. The listener now holds one pending socket for at most six seconds. Two consecutive restarts passed without another password or a new Plasma session. |
| Hostname connections without Samba | Own Rust UDP/137 responder implements bounded RFC 1002 name queries and node-status replies. Windows `nbtstat`, Windows RDP to `mai-pc`, FNRDP to `mai-pc`, and FNRDP to `FL-GF3196` pass. IP connections also pass. |
| Desktop video and input | NSCodec over TCP, live pixels, mouse clicking, scan codes, Unicode text, Ctrl+C, right Ctrl, Meta and Alt+F2 were exercised. |
| Plain text clipboard | Both directions, Unicode, multiline data and a 50-change Windows-to-host sequence. |
| Images | Both directions, exact 96 x 64 test image dimensions and colours. |
| HTML | Native Windows CF_HTML in both directions. A real rich-text editor retained bold, links, Hebrew and emoji; returned HTML retained link/bold markup. |
| RTF | Both directions; format-response ordering and termination checked. |
| Incoming Windows files/folders | Folder, nested binary, Unicode filename and empty file; byte hashes match. |
| Large file clipboard and host folder paste | 5 GiB + 123 bytes passes both ways between FNRDP Host and mstsc/FNRDP, plus both ways between FNRDP and the Windows host. Host folders paste fully into ordinary Explorer, including Unicode files, binary data and empty subdirectories. No Windows helper. |
| Native FNRDP file drops | Optional FNRDP extension transfers files, then creates a real Wayland drag on the host. Development client to Plasma 6.8 host passes with real local Wayland dragging and a remote application drop event. Reverse client drop-event injection also produces a real host drop and matching files. |
| FNRDP drag into Windows Explorer | Both a synthetic nested-folder drop and a real local Wayland file drag passed through the existing clipboard-and-Paste fallback. All three resulting file hashes matched. Windows 10 used Extended NLA/CredSSP. |
| Windows mstsc file copy/paste into host | With no companion running, copying a file in Explorer and pasting into remote Dolphin created the file with its SHA-256 matching. This is clipboard paste, not native drag-and-drop. |
| Initial multi-monitor layouts | Single, horizontal pair, negative-left pair and vertical pair passed independent Rust/FreeRDP NLA and live-pixel probes. |
| Separate fullscreen client views | With two independent client outputs, FNRDP created two windows: 1280 x 800 on output one and 900 x 700 on output two. Each displayed its own remote crop. No combined desktop was squeezed into the primary fullscreen view. |
| Live resize, fullscreen and windowed | FNRDP-to-FNRDP passes in both directions. A 900 x 600 window received 900 x 600 pixels at 100%; an 800 x 600 window received 1200 x 900 at 150%. The same NLA connection was retained. |
| Monitor removal | Removing the second client output changed the same session from two remote monitors to one. Both test applications moved from separate outputs onto the surviving output, within its bounds. |
| Physical layout restoration | Disconnect and takeover restore the saved physical output mode, scale, position, transform and priority. Verified development baseline: 2048 x 1152 at 60 Hz, scale 1.5, position 0,0, normal rotation, priority 1. Peer baseline: 1280 x 800, scale 1. |
| Application recovery on return | Both normal application windows were on the physical display and reachable after disconnect. Original per-application geometry is not snapshotted; this guarantees recovery, not exact old placement. Workspace membership and minimization are preserved. |
| Physical takeover | Successful physical authentication locks and ends only the matching account's remote desktop before returning it to the physical seat. The host completes its server-initiated close exchange with error information 5. Mere physical input or switching to a hosted VT opens the greeter and does not end the RDP session. The saved 1280 x 800, scale 1 physical layout returned. |
| Windows host regression | Latest Rust client probe passed all four Windows 10 layouts with NLA and non-black live pixels: 1280 x 800, horizontal 2560 x 800, negative-left 2560 x 800 and vertical 1280 x 1600. |

The reverse-direction injected drag source did not produce a reliable real local drag after the console logout/login cycle. The explicit client drop-event test passed. That distinction is retained instead of counting the failed source injection as a second genuine native-input pass.

## Partial or not working

| Feature | Current result / owner |
| --- | --- |
| Multiple sessions for one account | One RDP session per enrolled account. Simultaneous different users work. This does not implement several independent desktops for the same username. |
| Legacy username routing | Exact usernames and unique nine-character mstsc prefixes work. Ambiguous truncated prefixes cannot identify the intended account. Kerberos-based central dispatch is not implemented. |
| Windows mstsc local drag into host | **Not working with plain mstsc.** A real Explorer drag into the remote QML drop receiver produced no remote drop event. The Windows companion, its source, and its reserved-file marker handling were removed at the user's request. Ordinary file Copy/Paste remains supported; no Windows helper is shipped. |
| Drag into arbitrary Windows applications | **Not native OLE drag-and-drop.** FNRDP's fallback focuses the drop point and sends Paste. An open Explorer folder/Desktop works; unopened folder icons, arbitrary application objects, and drag-out need separate implementation/validation. |
| VM greeter rendering | **Environment workaround required on this VM.** Its adapter exposes no DRM render node. FNRDP automatically selects Qt Quick software rendering for desktops it starts on that adapter. PLM's greeter also crashed during a VT switch. The VM has separate `/etc/systemd/user/plasma-login.service.d/fnrdp-vm-render.conf` and `plasma-wallpaper.service.d/fnrdp-vm-render.conf` settings: `QT_QUICK_BACKEND=software`, `Restart=on-failure`, and `RestartSec=2`. Software rendering alone did not prevent the greeter crash; automatic restart recovered its login UI on the final cold boot. Its separate wallpaper service recovered after applying the corresponding setting. These VM-only workarounds are not in the FNRDP package. No PLM code was forked. |
| Exact original application placement | Not saved. Normal/dialog/utility windows outside usable monitor bounds are recovered onto a surviving display. Minimized/maximized/fullscreen state and every application minimum-size constraint need broader live coverage. |
| Client startup while its own console is locked | A test run retained old launcher-sized geometry until restoring and re-entering fullscreen after unlock. Track as client/Qt/Wayland resume work; normal unlocked windowed/fullscreen resize tests pass. |
| Resize latency | First output/capture replacement can take several seconds, with an earlier run near 10 seconds. Warm changes are quicker. No reconnect is needed, but instantaneous resizing is not claimed. |
| Per-monitor DPI, rotation and physical hardware | Pixel dimensions at 100% and 150% client scale checked. Mixed-DPI physical monitors, portrait hotplug and remote application DPI changes are not fully validated. |
| Clipboard file limits and lifetime | No fixed 512 MiB file or 1 GiB cache ceiling. Six clipboard directions passed 5 GiB full-file hash checks. There are no fixed application caps on file counts or file-list metadata bytes; disk capacity, system resources, protocol ranges and valid names still apply. Files edited during copying are not immutable snapshots. Host incoming files stream on demand after metadata publication. |
| Password changes | The NLA NT verifier is enrolled separately from PAM. Re-enroll after an account-password change. |
| Authentication extensions | Local NTLM-based NLA only. No Kerberos/AD, Extended NLA, Remote Credential Guard or Windows Hello implementation. |
| Physical audio hardware | Native FNRDP and mstsc microphone signal tests pass. No physical microphone, speaker, Bluetooth or hotplug validation. Playback uses PCM rather than a compressed codec. |
| Redirected filesystem limits | 5 GiB read/write/truncate and flush pass with both clients. Native POSIX metadata, links, ACL storage and locking pass. Windows standard range lock/unlock passes, but GETLK and Unix metadata APIs are unavailable on that path. Special files and complete NTFS semantics remain unsupported. |
| Printers | 2026.10-3 passes two-page PDF test jobs from both clients, using ordinary CUPS queues. Physical/vendor printer coverage and advanced options remain unverified; see the retest above. |
| Smart cards, serial/USB, cameras | **Unfinished FNRDP Host integrations.** No smart-card server, serial/USB forwarding or camera channel is implemented. Client checkboxes do not make these host features work. |
| Graphics acceleration and WAN transport | H.264 AVC444v2/AVC444/AVC420, RDPGFX and reliable TLS UDP are implemented; see the graphics follow-up. GPU/zero-copy, RDPEUDP2, lossy DTLS and FEC reconstruction remain unfinished. No near-native gaming or WAN-performance claim. NSCodec without RDPGFX passed a live test; separate AVC444v1, uncompressed RDPGFX and plain bitmap-only interoperability runs remain. |
| Gateway hosting and IPv6 listener | Not implemented in this host prototype. |
| Flatpak host/client distribution | Not packaged and tested here. Existing client preparation does not establish a working Flatpak host. |
| Recovery limits | Nested mstsc protocol failure is fixed; see the recovery follow-up above. Recovery remains subject to client retry limits and TCP timeouts. Interrupted file copies are not automatically resumed at a byte offset. |

## Why applications no longer stay on dead monitors

The host keeps the requested output arrangement and checks it against the compositor. Output creation/removal can trigger another compositor layout calculation; FNRDP repairs a conflicting arrangement. The host now snapshots and restores outputs through an isolated, version-negotiated Wayland adapter, including mode and transform. It no longer invokes kscreen-doctor for host monitor handling.

A separate trusted QML script uses KWin's scripting interface to recover application windows after FNRDP output changes. It chooses a surviving usable monitor, moves off-screen windows and clamps normal-window geometry into the available area. It excludes desktop surfaces, panels and menus, and does not change virtual-workspace membership. Debounced extra passes cover late application configure acknowledgments.

The client fullscreen-to-normal transition also restores its view's width/height bindings. Previously, the outer window resized while the remote view retained fullscreen dimensions.

## Portability and security boundaries

Logged-out startup uses the system PAM stack, logind, systemd and Plasma's existing locked-start option. Credentials are checked before a desktop can start. The system session launcher installs a temporary user-runtime KWin override and removes it on normal exit/error; it does not edit login-manager autologin settings. The compositor confirms locking before the physical layout is restored. Host shutdown also runs a lock-before-restore path, and the host is bound to its local authentication/seat helper so losing that helper stops network hosting. The root helper retains `ProtectHome=true` and `NoNewPrivileges=true`; systemd's user-bus proxy supplies the narrowly used session operations.

Host application logic, authentication, channels, name resolution, output handling and test probes are Rust. The KCM, native drop relay and window recovery adapter are QML. The KCM has only minimal existing C++ Qt registration/marshalling glue. Cargo has no third-party dependencies.

The installed host binary does not link Qt, KF, KWin or libkscreen libraries. Capture/input/output control still require the advertised compositor protocols. Window relocation uses the optional KWin QML adapter; the KCM necessarily integrates with KDE settings. The existing client still uses KWayland/libkscreen Qt adapters. This is reduced ABI coupling, not a promise that core Wayland alone supports capture, input injection or arbitrary window movement on every compositor.

The [KWin scripting API](https://develop.kde.org/docs/plasma/kwin/api/) and [KDE output protocol](https://github.com/KDE/plasma-wayland-protocols/blob/master/src/protocols/kde-output-device-v2.xml) are compositor integrations. Protocol versions are negotiated and missing interfaces return errors. Both running KWin 6.7.5 and 6.8.0 were exercised.

Network handling runs as the enrolled account with NoNewPrivileges and a private runtime/state directory. The root seat/PAM helper has no TCP listener. NT verifiers and TLS keys stay root-owned and are passed as systemd credentials; plaintext passwords are not stored. The name responder uses a DynamicUser with only the low-port capability. It answers short NetBIOS names on the local IPv4 network, not a full SMB service, DNS server or NetBIOS registration/conflict-election service. No Samba dependency was added.

The root seat broker owns physical-input relays once for the machine. Per-account authentication brokers retain their separate PAM boundary. The system PAM account hook runs after successful physical authentication and targets only that UID; SSH and systemd user-bus proxy sessions are excluded. Output recovery journals persist across host restarts and are applied when that account owns the physical console. The redirected-drive mount helper runs as the account, outside the network service's NoNewPrivileges sandbox, with a private same-user socket; the network service retains NoNewPrivileges. Version 2026.10-3 also installs the Rust CUPS backend described above. No generic USB helper was added.

The host requires NLA (RDP HYBRID, selected protocol 2). TLS-only and legacy RDP are rejected. Connection information identifies NLA/CredSSP. The client's existing KRDP clipboard fallback remains in place.

## Photos

Simultaneous-user retest: both clients used port 3389. Physical sign-in ended only the matching account; the other desktop stayed connected.

![FNRDP connected as fnrdpqa with its redirected folder](docs/images/host-simultaneous-2026-10-17/fnrdp-qa-connected.png)

![Windows mstsc connected as sy at the same time](docs/images/host-simultaneous-2026-10-17/windows-sy-connected.png)

![Windows stayed connected as sy after physical fnrdpqa login](docs/images/host-simultaneous-2026-10-17/windows-sy-survives-qa-login.png)

![Physical fnrdpqa desktop after takeover](docs/images/host-simultaneous-2026-10-17/qa-physical-login.png)

![Physical sy desktop after takeover](docs/images/host-simultaneous-2026-10-17/sy-physical-login.png)

Fresh boot: the remote desktop was created before any SSH login. The separate physical-console capture shows the protected login manager after its VM-specific greeter recovery.

![Remote desktop created after boot](docs/images/host-logged-out-2026-10-17/remote-after-boot.png)

![Final connected desktop](docs/images/host-logged-out-2026-10-17/final-connected.png)

![Negotiated NLA authentication](docs/images/host-logged-out-2026-10-17/authentication.png)

![Protected physical greeter while RDP is active](docs/images/host-logged-out-2026-10-17/physical-greeter.png)

![Physical login to the same RDP-created desktop](docs/images/host-logged-out-2026-10-17/physical-login.png)

![FNRDP native file drop after boot](docs/images/host-logged-out-2026-10-17/fnrdp-native-drop.png)

![FNRDP drag pasted into Windows Explorer](docs/images/host-logged-out-2026-10-17/fnrdp-to-windows-paste-drop.png)

![Windows clipboard paste into remote Dolphin without a companion](docs/images/host-logged-out-2026-10-17/windows-to-fnrdp-paste.png)

![Plain mstsc drag did not deliver a remote drop event](docs/images/host-logged-out-2026-10-17/mstsc-drag-no-event.png)

Combined desktop screenshots below show the independent VM outputs side by side. The 1280-pixel boundary separates the two client output surfaces; it is not a single fullscreen client view containing both desktops.

![Two independent client output views](docs/images/host-integration-2026-10-17/two-client-outputs.png)

![One client output after monitor removal](docs/images/host-integration-2026-10-17/after-monitor-removal.png)

![Normal client window connected to Plasma 6.8](docs/images/host-integration-2026-10-17/windowed-plasma-6.8.png)

![Native folder drop received on Plasma 6.8](docs/images/host-integration-2026-10-17/native-folder-drop.png)

Earlier takeover and rich-text photos remain under `docs/images/host-takeover-2026-10-17/`.

## Validation and building

- 109 Rust unit tests and two integration tests pass; four environment-dependent tests are intentionally ignored in the ordinary suite.
- Strict all-target Rust Clippy passes.
- Packaged CTest passes. Connection-bar UI regression check passes, including restored view sizing.
- Windows Rust input and screenshot QA probes compile with warnings denied. They are disposable test tools, not a Windows connection companion.
- `make fakeroot BUILD_DIR=build-host` completes, including `.PKGINFO`, `.INSTALL`, desktop/MIME integration, host/KCM, services and QML helpers. No Remmina conflicts/replaces were added.
- The live Windows host monitor probe passed four layouts with the final Linux sources.

Build with the system dependencies documented in README, then run `make fakeroot`. Installing the staged files does not enroll a user or expose an unauthenticated host. Use the Remote Desktop KCM to enroll and enable hosting. Windows users connect with ordinary mstsc and use clipboard Copy/Paste for files.

## Clipboard transfer reliability - 2026.10-6 draft

The host now treats a streamed file selection as files even when Explorer also
advertises text or preview-image formats. It clears the previous selection while
retrieving the new descriptors, uses declared nonzero sizes for streaming and
queries missing or zero sizes before publishing file metadata, rejects inconsistent
metadata and invalid or empty ranges, and verifies the completed cache size.
A format failure must not silently paste an old image or a thumbnail under a
file's name. Ordinary pixel/image clipboard offers retain the PNG/DIB path.

The 2026-10-26 file-selection follow-up also removes the former 1,000 host
entry and 10,000 client entry limits, plus file-list byte, staging and retained
selection caps. The 15,001-file descriptor regression exceeds 8 MiB, publishes
metadata without size queries, and still rejects malformed descriptor lengths.
The client regression validates and stages 10,001 folders plus 600 files.

The 2026-10-26 follow-up removes one serial size request per nonempty file
when the source supplies FD_FILESIZE, including Windows and FNRDP senders.
The regression with 100 declared nonempty files publishes metadata without
any size requests. Missing sizes still require requests, and declared zero
sizes are checked so a false empty descriptor cannot silently create an empty
native copy. Live Windows 11 paste timing remains a physical test.

A same-user, read-only FUSE view lets native KIO copies start while bytes are
arriving. Reads wait for the requested bytes; interruption, transfer failure or
controller death returns an error instead of premature EOF. File payloads are
requested when an application reads the offered files, not merely when Copy is
pressed. The view starts during connection setup, reuses the packaged `fuse3`
dependency, and is removed with its session. No Windows companion is installed.
The destination application owns a single native copy job for streamed pastes
and drops, including the time spent receiving network bytes. Its expanded details
show current filenames, source/destination, byte/file totals, speed, average speed,
a graph, remaining time, pause and cancellation. FNRDP does not publish a duplicate
receive job for that copy. Only the eager fallback without a streaming view uses
a separate FNRDP job, with the same icon name as the installed FNRDP client.
The view remains read-only but reports ordinary owner permissions so copied files
and folders remain writable. A pasted generation stays pinned while its
source is renamed or the clipboard is replaced.

FNRDP's native drop extension still creates a real Wayland drag at the requested
position. A rejected drag, helper failure or timeout can fall back once to Paste
at that position. Before sending Paste, the host verifies that its exact original
file offer still owns the clipboard. A newer selection cancels the fallback.
Disconnect cancels the operation rather than replaying it later.

File streaming remains on the static `cliprdr` channel over TCP. TLS sessions
protect those bytes independently of graphics-channel UDP migration. Standard
MS-RDPECLIP does not carry a source SHA-256 field, so this change does not claim
an automatic peer-provided SHA-256 verification protocol. Size/range/error checks
run in production; the following tests independently compared full source and
destination SHA-256 values and lengths.

VM-only validation on 2026-10-24:

- Windows 10 MSTSC to the Fluff host: six real 7z archives, from 90 bytes to
  209,715,435 bytes, copied in groups and matched exactly. All six received
  archives passed Windows 7-Zip under Wine. The received 200 MiB archive also
  opened and passed Test in the actual 7-Zip File Manager.
- A 209,715,200-byte executable-data fixture, archive and PNG passed Windows 10
  MSTSC to Fluff with expanded native progress. The executable fixture is a
  Windows 7-Zip PE with deterministic padding, transferred as data only; it is
  not the reported Zoiper download. The supplied Zoiper download endpoint
  redirected to a different download page during this run.
- Native FNRDP to Windows 10 and Windows 11: grouped files matched after a source
  was renamed and the clipboard replaced during copying. Return copies through
  native KDE file-copy jobs matched again, including both 200 MiB Windows 11
  archives and the Windows 10 executable fixture.
- Native FNRDP to Fluff: grouped archives/image files and reverse copies matched.
  A 416 MiB archive group completed after a source rename and clipboard change.
  The real Wayland drop reached Dolphin at the requested position. Deliberate
  drag rejection and helper exit both exercised the Paste fallback; replacement
  of the clipboard before fallback left the destination empty.
- Windows image pixels pasted directly into native LibreOffice Draw. The saved
  document's embedded image matched every decoded source pixel, 256 x 160.
  Native FNRDP pixels pasted into Draw and Windows 10/11 Paint; their copied-back
  selections returned as 160 x 96 pixels, with no file URLs.
- Cancel during an active 600 MiB group stopped the stream and left no partial
  destination file. Killing an isolated clipboard controller while a native read
  was blocked released the reader and unmounted its view in 0.030 seconds.
- A final mixed group with a true empty file, 200 MiB executable, archive and PNG
  matched every size and full SHA-256 after all sizes were checked before offering
  file URLs. No payload bytes were downloaded before Paste. A false zero-size
  descriptor is rejected before native applications can treat it as an empty file.
- The exact rev5 system-FreeRDP pinned-generation regression passed again,
  including source rename, repeated locks and independent overlapping locks.
- Plain MSTSC Explorer-to-session drag sent no file offer or drop coordinates
  to the Fluff host. The same Windows 10 to Windows 11 drag transferred nothing;
  clipboard paste of the same archive succeeded with matching size and SHA-256.
  No host-only implementation can reconstruct a gesture/file which this client
  did not transmit. Do not represent this as working MSTSC drag-and-drop, or
  paste an unrelated old clipboard selection as a guessed fallback.

Photos and complete test manifests are kept outside the application repository.
The release build and strict all-target Clippy check are clean. The full Rust
suite passed 306 unit tests and seven integration tests; environment-dependent
live fixtures remain explicitly opt-in. Audio and graphics implementations were
not changed by this clipboard work.

Single-job progress follow-up:

- Standard Windows 10 MSTSC to Fluff copied a four-file 800 MiB group and an
  eight-file 1.6 GiB group with one native copy notification. Expanded live
  screenshots show the current filename, bytes, graph, speed, average speed and
  ETA. All twelve destination sizes and SHA-256 hashes match the Windows sources.
- Native FNRDP drag-and-drop offered the verified file view before downloading
  the payload; choosing Copy Here streamed the 200 MiB archive through one native
  copy job, with matching final size and SHA-256.
- Cancel on the sole native copy notification stopped the streamed drop and left
  its destination empty. A final Windows file-and-nested-folder paste matched
  all three hashes; destination files and folders accepted owner writes, while
  opening the virtual source for writing failed with EROFS.
