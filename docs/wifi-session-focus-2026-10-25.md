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

The physical Acer benchmark with automatic scan management is the next test.
Earlier manual-pause benchmark results do not certify this build's physical
gaming feel. The second physical monitor remains pending as requested.

## Reproduction

On a disposable authorized Linux VM with no Wi-Fi radios or running scan helper,
build `tests/live/network_scans.rs` with Rust 2024 and `-D warnings` to
`/tmp/fnrdp-radio-integration`, then run `tests/live/network_scans.sh` as root,
passing the absolute candidate `fnrdp-host` path. It requires system `ip`, `iw`,
`hostapd`, `wpa_supplicant`, `dbus-daemon` and the `mac80211_hwsim` kernel module.
These are QA tools, not application dependencies. The fixture creates a private
bus and network namespace and cleans up its radios/processes afterward.
