# mstsc fatal error 5 resource investigation - 2026-10-27

## Scope and interpretation

Harry reported a 64-bit Windows 10 mstsc client with one monitor failing in under
one hour. The reported fatal error has not been reproduced in the lab. Verified
cleanup defects are distinguished from that unresolved report. No rendering,
codec-selection, color, pacing, bitrate or audio algorithm is changed.

Microsoft's client `OnFatalError` table identifies fatal 5 as invalid internal
state and fatal 2 as out of memory. Server Error Info codes are a different
namespace. The dialog's memory wording alone does not identify the exhausted
resource or establish that either machine ran out of RAM.

Source: https://learn.microsoft.com/en-us/windows/win32/termserv/imstscaxevents-onfatalerror

## Environment

- Windows 10 x64 VM, build 19045; mstsc 10.0.19041.4717.
- One 1366 x 768 desktop; normal bitmap persistence enabled in the long run.
- Each test VM has about 8 GiB RAM; both still had more than 5 GiB available
  during the active run. This is a measured run, not a low-memory assumption.
- Linux test VM: FreeRDP 3.32.2, FFmpeg 9.0.2, KWin 6.8.1, Qt 6.12.0.
- The test VM selected libx264 AVC420 after probing unavailable hardware codecs.
  Encrypted UDP bound successfully; Windows event 1402 confirmed hardware memory
  for its frame buffer. No audio or clipboard payload was enabled in this test.
- A separate physical AMD machine tested h264_vaapi and GPU color conversion at
  1920 x 1080, 30 frames/s, without taking over its desktop.
- The tested host SHA-256 matches the final Release build:
  `21303d2109e98dc21826adce3c91c2f45ae870397e1f0bbbb015832a2707f838`.

## Regressions and build

- Clean Release build: no compiler warnings.
- 383 regular tests passed serially.
- 2,000 injected surface setup failures: all created client surfaces retired in
  reverse order; successful setup transfers ownership without deletion.
- Raw-mode codec lifetime test: unused H.264 history retired without initializing
  another codec at raw desktop dimensions.
- Real EGL presentation test: old bookkeeping grew from 15 to 143 descriptors
  across 128 presentations; fixed code stayed at 14. Pixels remain correct.
  A separate 2,000-cycle test retains pending fences and releases completed ones.
  This FNRDP-client defect does not explain a failure in Windows mstsc.
- One parallel repeat of an existing AVC444 test stalled in the system WinPR
  default thread-pool mutex. Its stack was saved; the exact test passed alone,
  followed by the complete serial suite. No codec/threading workaround was made.

## Hardware encoding soak

Passed 4,200 seconds (70 minutes), 126,000 frames. Every frame retained hardware
AVC420 encoding; GPU color conversion remained enabled. Open descriptors plateaued
at 13 and RSS at approximately 320 MiB. AMD per-process GPU accounting also stayed
flat (about 50 MiB VRAM and 24 MiB GTT, deduplicated by DRM client ID).

## mstsc session soak

Results are being finalized. The session began at 07:19:24 UTC. The 58-minute
reconnect-token refresh completed at 08:17:25 UTC without a disconnect.

Two harness limitations were identified rather than attributed to FNRDP:

1. An initial launch had a ten-minute Scheduled Task limit. It was stopped by
   that launcher, corrected, and excluded from the uninterrupted run.
2. The first long trial kept its connection but the VM output entered power
   saving after about fifteen minutes. It therefore contains an idle interval
   and is not presented as seventy minutes of continuous graphics stress.
   Waking the output restored frame delivery immediately. A fresh seventy-minute
   fixture wrapped in KDE's temporary power/screensaver inhibitor began at
   08:23:25 UTC on the same mstsc connection. Frame-delivery logs are checked
   throughout this active run, alongside resource samples.

## Reproduction and evidence

`tests/live/MemoryChurn.qml` alternates text/cache churn, moving gradients and idle
phases. Run it in the target Wayland session with
`kde-inhibit --power --screenSaver qml6 tests/live/MemoryChurn.qml`.
`tests/live/WindowsProcessResources.rs` uses system APIs and must run in mstsc's
interactive Windows session; cross-session GUI counts of zero are invalid.

The opt-in Rust `hardware_avc420_memory_soak` test requires an authorized hardware
encoder. Set `FNRDP_MEMORY_STRESS_SECONDS=4200` and
`FNRDP_MEMORY_STRESS_REPORT=/path/report.jsonl`, then run that ignored test alone.
It records encoder identity, conversion path, memory and descriptors, and rejects
hardware failures or software fallback.

The baseline files here are a short previous-release sample, not a controlled
long-duration before/after comparison. Raw long-run measurements and selected
log evidence are retained with the final results; connection profiles and
credentials are excluded.
