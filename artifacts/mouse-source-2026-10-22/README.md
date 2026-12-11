# Captured camera source-transition regression

## Cause and scope

The original symptom was an active capture with an invisible pointer and a
camera that stopped or returned toward its starting angle. Capture detection
alone did not explain it. TF2's Steam sniper process mapped SDL2-compat
0.3200.72 and SDL3 0.4.16, although the host system supplied SDL3 0.4.18.

The upstream [SDL correction](https://github.com/libsdl-org/SDL/pull/16267)
refreshes cached axis metadata when Xwayland changes the master pointer's
source. The [Steam Runtime report](https://github.com/ValveSoftware/steam-runtime/issues/857)
describes the same delta-of-deltas failure in TF2.

A temporary per-game SDL override isolated the cause, but was not accepted as
the product solution. It was removed through Steam Properties. The final TF2
test used empty launch options and verified that only Steam's original SDL3
0.4.16 implementation was loaded, with no `SDL3_DYNAMIC_API` environment entry.
No Steam runtime or game binary was overwritten.

## FNRDP changes

- Convert desktop targets into relative fake-input movement from the current
  compositor position, preserving the source type used by physical mice.
- Order previous input before querying the position, including application
  warps, and retain fractional logical coordinates for mixed monitor scales.
- Ignore stale absolute positioning while the compositor reports capture;
  continue forwarding button transitions and original captured relative counts.
- Release held ordinary buttons with a zero-delta relative PDU when supported,
  instead of replaying stale desktop coordinates.
- Track held buttons identically in the host's absolute and relative callbacks.

Rust owns the protocol, conversion and tests. The existing QML extension adds
only a typed KWin position getter in its minimal C++ binding. The read-only
position request is local, bounded and same-UID authenticated. It is used only
for active input. Input injection still uses the existing Wayland fake-input
protocol. Unsupported adapters retain the previous absolute desktop fallback.

## Evidence

The root-free SDL fixture observes only its own window. It counts both net
motion and absolute travel. A persistent synthetic pointer prevents headless
device creation/removal from contaminating the sample.

| Test | Sent | Received / result |
| --- | --- | --- |
| Actual Steam SDL 3.4.16, absolute source before capture | 360,-120 | -594,-402; next sample -3,+1 |
| Steam sniper fixture with corrected system SDL, diagnostic only | 360,-120 | 360,-120 |
| Isolated VM, unchanged Steam SDL, absolute control | 360,-120 | -637,-391 |
| Isolated VM, unchanged Steam SDL, relative desktop path | 360,-120 | 360,-120, travel 360/120 |
| Same old-library VM, 25 release/relative-position/relock cycles | 360,-120 each | All 25 exact; no cancellation |
| Same old-library VM, 12 focus/minimize/restore/fullscreen cycles | 360,-120 each | All 12 exact; turns retained after motion stopped |
| Unmodified TF2, Acer to shy-pc | Physical broad camera movement | User: locks and turns normally |
| Same running unmodified TF2 after RDP reconnect | Physical camera movement | User: camera still moves normally |

The real reconnect snapshot showed capture inactive during reconnect, then
automatically active again with the focused game. No test-only capture request
was used for the final TF2 checks. The temporary replacement-library game test
is diagnostic evidence only and is not counted as the final acceptance test.
The real client also released capture on Win+Alt+M, stayed released in the TF2
menu, and automatically relocked when Escape returned to the game.

Some earlier setup checks were not valid acceptance samples: a pointer-less VM
lost initial counts while creating its first device, and a crude legacy warp
probe did not preserve counts. The fixture now supports a persistent pointer;
the legacy warp model remains unqualified. Early automation also inspected
frames that did not yet reflect the latest menu input; final physical camera
checks supersede those setup observations.

## Build validation

- Release build on the KDE 6.8 dev VM.
- Full Rust suite, including coordinate/capture, held-button release and queue
  count/order regressions; integration tests also passed.
- Strict Clippy with warnings denied.
- Real libwayland observer tests: fragmented position query, lock notifications,
  position-only readers, finite coordinate bounds and lifecycle cleanup.
- Standalone mouse lab and SDL fixture tests.

One initial parallel test run hit a vault-lock conflict in an unrelated existing
test. The isolated vault test, full serial suite and a later ordinary CTest run
all passed. It was not suppressed or counted as a passing initial run.

This record does not establish input-to-photon latency, every SDL/Proton version,
or resolution of the separate Overwatch hero-selection issue. Physical feel and
synthetic count preservation are reported separately.

## Installation sync

The dev VM, test VM, shy-pc and Acer have matching hashes for all 24 current
runtime files in [the manifest](runtime-sha256.json), including the client,
host, CUPS backend copy, settings module and selected compositor adapter. Old
adapter directories may remain mapped by existing desktops; the installed
entrypoint selects the new adapter without replacing a loaded library in place.
