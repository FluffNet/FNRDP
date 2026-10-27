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
  1920 x 1080, 30 frames/s, without taking over its desktop. This exercises
  encoder/conversion resource use, not the complete Windows hardware-decoding
  path, and does not establish equivalence to Harry's hardware or driver setup.
- The memory-cleanup host used for the long session had SHA-256:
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

The same mstsc process stayed connected from 07:19:24 UTC until the deliberate
QA task stop at 09:36:02 UTC (over two hours). The corrected active fixture ran
08:23:25-09:33:25 UTC, seventy minutes, without the reported fatal error.
There were 561 graphics performance records during that active interval; the
largest gap was 14.998 seconds, consistent with the deliberately idle phases
and five-second reporting cadence. Both reconnect-token refreshes, at 08:17:25
and 09:15:25 UTC, completed without a disconnect; the second was under load.

| Resource during active sample | Observed range |
| --- | --- |
| Host RSS | 160.3-171.6 MiB |
| Host descriptors / threads | 108-110 / 24 |
| mstsc private memory | 176.7-177.3 MiB |
| mstsc handles / threads | 1,170-1,172 / 28-29 |
| mstsc GDI / USER objects | 81-82 / 66 |
| mstsc graphics commitment | 113.0 MiB throughout |

Host RSS fluctuated; its final five-minute median was 167.7 MiB, versus
161.5 MiB in the first five minutes. Virtual size was essentially unchanged.
This does not demonstrate runaway growth or reproduce Harry's failure.
After teardown settled, host descriptors were 16, threads 7 and RSS 113.9 MiB.
A brief initial post-disconnect snapshot was lower before recovery work settled;
the retained post-teardown series records the settled value.

Selected five-minute samples and `summary.json` retain the ranges, medians and
SHA-256 hashes of the full local measurements. `graphics-continuity.json` records
the active interval. Full raw results are retained outside the repository in
`fnrdp-test-results/2026-10-27/memory/` in the working project.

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
phases. The text phase deliberately replaces many small regions with unique
content; its traffic rates are not a normal-desktop bandwidth benchmark.
Run it in the target Wayland session with
`kde-inhibit --power --screenSaver qml6 tests/live/MemoryChurn.qml`.
`tests/live/WindowsProcessResources.rs` uses system APIs and must run in mstsc's
interactive Windows session; cross-session GUI counts of zero are invalid.

The opt-in Rust `hardware_avc420_memory_soak` test requires an authorized hardware
encoder. Set `FNRDP_MEMORY_STRESS_SECONDS=4200` and
`FNRDP_MEMORY_STRESS_REPORT=/path/report.jsonl`, then run that ignored test alone.
It records encoder identity, conversion path, memory and descriptors, and rejects
hardware failures or software fallback.

The release package was inspected: these optional fixtures, probes and reports
are not installed. The Rust soak is compiled only for tests and runs only when
explicitly selected.

The baseline files here are a short previous-release sample, not a controlled
long-duration before/after comparison. Raw long-run measurements and selected
log evidence are retained with the final results; connection profiles and
credentials are excluded.

## Fault injection and log visibility

Fault senders were built only in a private, separate source tree. They were not
included in the candidate package or PR. Their services used a separate port and
were time-limited. The Windows harness placed only its own mstsc child in a
memory-limited job; it did not reduce overall VM RAM or alter other processes.

| Deliberate condition | Windows observation | Host observation |
| --- | --- | --- |
| Restore from an invalid cache slot | Generic protocol-error dialog; event 1026 reason 3334 | Peer reset, last error 0x0002000d, memory snapshot |
| Create an invalid oversized surface | Same generic protocol-error dialog and reason 3334 | Peer reset and memory snapshot |
| 96 MiB mstsc private-commit cap with short ordinary graphics churn | Connected; no fatal dialog in this short trial | Normal connection |
| 64 MiB cap, repeated | Generic protocol-error dialog, not the reported fatal-5 dialog | Reset recorded by unchanged normal candidate |
| Explicit server ERRINFO_OUT_OF_MEMORY=6, at startup and after activation | Client exited with event 1026 reason 2; no matching fatal-5 dialog captured | Server reason 0x00010006 and memory snapshot recorded |

None of these tests reproduced Harry's exact fatal-5 dialog. A generic client
protocol failure can result from controlled client allocation pressure even with
ample whole-VM memory. That does not establish memory pressure in Harry's VM.
The tested reset paths closed TCP before their dialog remained visible; the
wording of Harry's warning alone cannot establish whether his connection stays
alive until acknowledgement.

Normal host stderr/stdout is captured by journald. The installed QA VM retained
journals from previous boots. Retention depends on the system's journal policy;
a live ISO's ephemeral storage is lost on reboot unless logs are exported.
Use `journalctl -u fnrdp-host@USER --since "YYYY-MM-DD HH:MM:SS"` and collect the
matching Windows TerminalServices-RDPClient/Operational events. Incoming FreeRDP
errors, MCS disconnect reasons, outgoing server Error Info reasons, Windows
OnDisconnected reasons and private OnFatalError codes are separate namespaces.
A client-only fatal code is not automatically transmitted to FNRDP.

The final logging-only addition explicitly records `server_error_info=N` before
a deliberate close. An intentional QA host restart verified
`server_error_info=1`, followed by teardown and a healthy service restart.
The earlier long-run host hash above predates this log line; no memory/rendering
algorithm changed after that soak. The final build also reports the retained VA
surface count in the existing periodic GPU stage log, without altering the pool.
This counts cached GPU conversion/import targets, not all driver allocations or
the Windows decoder's picture buffer.
The final host SHA-256 is
`aab9dfe14af0b04b0999dd8d83f0a6b2748fa3cccecef77efc8ab28b0d7e71f7`.
Its Release build had no compiler warnings, all 383 regular tests passed serially
again, and a separate 15-second hardware check confirmed the counter stayed at
one cached VA surface. The original long soak was not represented as a rerun
of these final logging-only additions.

## Remaining coverage gap

The user reports Harry used 2026.11-1, a recent Intel iGPU on the Fluff Linux
host, and a Windows VM client (possibly VirtualBox; its RAM is unknown). The same
VM apparently worked against his Surface. The actual selected FNRDP encoder and
Intel driver version have not been captured. Hardware availability alone does
not establish that the hardware encoder was selected.

AMD and Intel share FFmpeg's h264_vaapi interface but use vendor-specific VA-API
drivers. The source requests two H.264 references, zero B frames and async depth
one; this is not proof of the actual Intel stream's decoder requirements or
resource behavior. No Intel codec parameters or rendering behavior were changed.
The AMD soak cannot rule out an Intel-to-virtual-GPU interaction or an encoding
pattern that exposes a client resource problem. The Acer Intel test machine was
not reachable, so no Intel hardware soak is claimed.

Primary interface reference: https://github.com/intel/intel-vaapi-driver
Client disconnect reasons: https://learn.microsoft.com/en-us/windows/win32/termserv/imstscaxevents-ondisconnected

The original screenshot's exact mapping to the ActiveX event namespace remains
unconfirmed without its client event trace. The documented OnFatalError table
is useful context, not a reproduced diagnosis of the screenshot.
