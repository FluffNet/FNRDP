# Focused-session Wi-Fi scan policy - 2026-10-25

The Acer's connected Intel 7265 adapter was performing background scans about
33 seconds apart. The scans coincided with roughly 100-120 ms LAN delay spikes
and 35-46 presented FPS during Lost Coast, while typical decoder work remained
9-13 ms. Earlier temporary scan-pause comparisons removed those scan events and
improved delivery; they did not eliminate every short frame gap. Packet recovery
and occasional decoder work remain separate possible sources of brief stalls.

## Implementation

QML reports connection/focus changes to a Rust worker. Only a focused connected
session requests a pause, including normal windows and any active session output.
The launcher never requests it. The optional on-demand system service runs
independently of host enablement and uses the installed system wpa_supplicant
control interface. No network-manager frontend update or additional Cargo crate
is needed. Saved profiles, audio, encoding, quality and transport policy are
unchanged.

Each connected adapter retains its own original live `bgscan` value. Provider,
interface index, network ID and profile identity prevent restoration into a
replacement adapter or network. Removed network IDs are retired. Durable
root-private originals precede live changes. Client bus-owner loss, a 15-second
stale lease, service stop and helper restart provide independent restoration
paths. Newer external settings are preserved. Reboot resets these live settings
and the `/run` journal together.

Five-second renewals are local IPC on a worker thread. They neither initiate
network scans nor query adapter state when nothing changes. Adapter events
trigger reconciliation; bounded retries cover temporary control failures.
Disconnected adapters continue discovery/reconnection, and explicit UI scan
requests are not blocked. Unsupported network backends fail softly.

## Validation

- Full Rust suite: 332 unit tests and eight integration tests passed; 34
  environment-dependent tests remained explicitly ignored. Strict all-target
  Clippy and Release fakeroot staging completed without warnings or errors.
- Three hwsim radios in an isolated VM network namespace: one access point and
  two connected stations with different original policies. Rapid focus changes,
  overlapping clients, adapter disconnect/reconnect, interface reattachment,
  real virtual-device replacement with a new ifindex, helper SIGKILL/restart,
  stop-post restoration and expiry of a live but unrenewed client all passed.
- Crash-recovery journal serialization has a real disk round-trip unit test,
  including restored adapter identity, original value and mode 0600. Integration
  tests also restart the actual helper from its written journal.
- Steady renewal sample: maximum local round trip 0.403 ms; the helper accumulated
  zero scheduler CPU ticks over 15 seconds. This measures helper overhead, not a
  guarantee about game frame timing on every machine.
- Installed systemd/D-Bus activation passed while the main host was stopped.
  An inactive `nobody` caller was denied. Systemd recovered a killed helper,
  and stopping it ran the cleanup command. Host enablement stayed unchanged.
- Real Acer Intel 7265: focused launcher left `"simple:30:-70:86400"` intact;
  focused normal and fullscreen sessions paused it; focus loss to Konsole,
  minimization and disconnect restored that exact original. Fresh connection
  and connected-session restart resumed the pause. Helper SIGKILL recovered
  and renewed the focused lease in 4.063 seconds; client SIGKILL restored the
  original in 0.159 seconds and left an empty journal. These times include the
  external test observer and are not compositor-event latency measurements.
- The same package and complete per-file SHA-256 manifest were installed on
  the development VM, Acer and shy-pc. The running shy-pc account host also
  matches the installed executable. The second wired peer VM remains pending:
  SSH works, but administrative authentication was unavailable during this run.

## Physical Lost Coast benchmark

With automatic scan management active, a 142-second steady camera section
delivered 60.053 decoded FPS and 59.546 unique presented FPS. The lowest rolling
one-second presentation count was 57. Three presentation gaps exceeded 40 ms:
48.783, 48.295 and 42.466 ms; none exceeded 60 ms. Presentation gap p95 was
24.294 ms. Decoder time p50/p95/p99 was 11.985/15.557/16.729 ms.

No Wi-Fi scan events or transport recovery events were recorded. Host RTT had
median 1.14 ms, p95 4.06 ms and maximum 24.8 ms. The full 190-second ping observer
received every one of its 1,887 probes. The two largest presentation gaps
followed 49.801 and 51.080 ms arrival gaps, with nearby decoder work about
7-12 ms. This locates the delay before decoding; it does not by itself separate
the host capture/encoder from Wi-Fi scheduling. The third gap combines a
31.940 ms nearby arrival gap with decoder work reaching 15.529 ms.

The earlier recurring scan-associated 100-120 ms stalls and presentation drops
into the 30s were absent in this run. Brief remaining gaps are recorded rather
than described as perfectly smooth delivery. Audio, codec and graphics quality
settings were unchanged. No screenshots or screen recording ran during the
timed camera sequence; a few log reads were made over SSH. The post-run image
was already Steam launching CS2 and is not a Lost Coast result photograph.

## Physical CS2 benchmark

The selected CS2 FPS Benchmark workshop map ran after the user authorized GO.
Mouse capture activated during the test and released again afterward. Four
continuous update segments, separated by loading/countdown pauses and trimmed
by 0.5 seconds at each boundary, supplied 110.273 measured seconds: 60.006 decoded
FPS and 59.335 unique presented FPS. Presentation gap p95/p99 was
23.994/28.903 ms; five gaps exceeded 40 ms and one exceeded 60 ms.

The largest presentation gap was 83.199 ms early in the run. It followed an
82.830 ms arrival gap between tiny 480-byte and 1,041-byte updates; nearby
decoder times were 12-15 ms. The three later long segments presented at
59.425, 59.176 and 59.464 FPS, with maximum gaps of 36.919, 57.557 and 40.170 ms.
Do not classify the early gap as decoder overload or proven packet loss. No
screen recording was taken to establish its exact scene/loading context.

Decoder p50/p95/p99 was 11.499/15.338/16.430 ms. No scan or transport recovery
events were recorded. Host RTT median/p95/max was 1.13/3.69/10.8 ms across the
measured segments. The user reported that the result looked very smooth and
then powered off Acer. The post-run image shows CS2's main menu, not the map's
scoreboard. Automatic scan restoration had already passed the separate real
focus/disconnect/crash tests; a final read after shutdown was unavailable.

The installed test package was verified identically on dev, Acer and shy-pc.
A subsequent exact-source fakeroot rebuild changed Qt resource/build metadata
in the client and settings module; the client `.text` section and complete Rust
host executable remained identical. That rebuilt staging has its own manifest
and was not substituted during either benchmark. No new application logic was
introduced after the tested package.

The second physical monitor remains pending as requested. Physical feel is
separate from these timing measurements.

## Reproduction

On a disposable authorized Linux VM with no Wi-Fi radios or running scan helper,
build `tests/live/network_scans.rs` with Rust 2024 and `-D warnings` to
`/tmp/fnrdp-radio-integration`, then run `tests/live/network_scans.sh` as root,
passing the absolute candidate `fnrdp-host` path. It requires system `ip`, `iw`,
`hostapd`, `wpa_supplicant`, `dbus-daemon` and the `mac80211_hwsim` kernel module.
These are QA tools, not application dependencies. The fixture creates a private
bus and network namespace and cleans up its radios/processes afterward.
