# FNRDP Mouse Lab

Small standalone Rust/QML fixture for an FPS-style camera. It requests real
Wayland `zwp_pointer_constraints_v1` and `zwp_relative_pointer_manager_v1` on
its own Qt surface. It never warps or repeatedly recenters the cursor. It can
also run locally without FNRDP, making it an independent remote lock target.

Rust owns the camera, relative input, movement, clipping and scene projection.
QML owns the window and drawing. `bridge.cpp` only adapts Qt/QML calls to Rust.
The fixture reuses FNRDP's Wayland pointer code and bounded JSON adapter, with
system Qt, Wayland and json-c libraries and no additional Rust dependencies.

Build on a Linux/Wayland development machine with Qt 6.8 or later:

```sh
cmake -S tests/mouse-lock -B build-mouse-lab
cmake --build build-mouse-lab -j2
ctest --test-dir build-mouse-lab --output-on-failure
./build-mouse-lab/fnrdp-mouse-lab
```

The executable can also accept an explicit QML path as its first argument,
followed by `--fullscreen` and `--report` (one-second diagnostic readings).
Default sensitivity is 0.035 degrees per raw count; the slider changes only
this fixture's camera, not desktop pointer speed or FNRDP's forwarded counts.

- Click the scene or Lock mouse to request capture. The status changes only
  after the compositor confirms it.
- Move the mouse continuously in one direction. Yaw should turn indefinitely
  without reaching a screen edge. Pitch stops at 89 degrees up/down.
- Use WASD (English keyboard layout) or arrow keys to move; F11 toggles fullscreen.
- Escape releases the application's lock. Closing or losing focus also releases
  it and clears held movement keys.
- In FNRDP, Win+Alt+M must independently release the client's local lock.
  Check Quick settings / Release mouse too. The remote app can remain in its
  requested-lock state until Escape is forwarded to it.
- Drop/reconnect the RDP session and check that the local desktop retains a
  usable pointer while disconnected. Close the app while locked and check
  release at both ends.

The grid and pillars are a lightweight projected scene, not a game renderer.
Motion batches count GUI polling batches, not hardware events. This fixture's
Canvas update rate is not a valid host graphics benchmark. Physical mouse feel
must be checked separately from synthetic input and camera-model unit tests.

## Automatic lock implementation - 2026-10-21

The original failure was a missing application-lock notification: the remote
app held a real Wayland lock, but the client had not requested one. FNRDP now
loads a user-session KWin QML extension when an authenticated desktop session
opens its control channel. A minimal Qt binding to runtime-resolved KWin accessors supplies the display,
socket and initial lock to Rust. The Rust observer uses the public libwayland
protocol logger to observe confirmed lock/unlock events and resource teardown.
It never inspects protocol arguments, cursor visibility, input or clipboard data.

The extension is loaded through the existing KWin user-session scripting API.
It needs no replacement compositor, startup adapter, preload, added capabilities,
root process or input-device permissions. It accepts only same-UID readers on
a mode-0600 socket associated with the captured compositor. The last reader's
disconnect stops that exact script instance, including after a host crash.
A one-shot bootstrap timeout removes an extension whose host never connects.
No observer or recurring timer is retained between sessions.

Since 2026.12-2 the adapter discovers the exported accessors and Qt object
interfaces it needs at runtime, without KWin headers, private member offsets or
an exact build/runtime version gate. Compatible KWin updates do not require an
adapter rebuild. See [compatibility details](../../docs/POINTER-COMPATIBILITY.md).
Unsupported compositors retain ordinary desktop input; automatic application
lock observation is currently implemented for KWin only. The client uses
standard Wayland pointer constraints and relative motion.

## Validation

- VM-to-VM: automatic lock, Escape release, relock, Win+Alt+M override,
  disconnect and killed-host cleanup passed. A different UID could not open
  the observer socket.
- `wayland_motion.rs` is a root-free input source for an explicitly selected,
  owned compositor. Its 120 reports of (3,-1) traversed the real client lock and
  RDP path and arrived as exactly (360,-120), producing 12.6 degrees yaw and
  4.2 degrees pitch. The isolated VM repeat avoids physical input contamination.
  `native_motion.rs` is the older root-only uinput diagnostic, not a runtime
  requirement.
- Real libwayland tests exercise lock/unlock events, resource destruction,
  multiple status readers, last-reader teardown and socket cleanup. Reader
  tests cover fragmented packets and release on EOF.
- Acer to shy-pc: HL1's lock was detected automatically. An old running game
  instance returned its camera to the same view even with host-local relative
  input and a continuously active lock. A clean game restart with the game's
  own fullscreen option cleared that symptom. Fixed local and forwarded inputs
  then held their turns; the user confirmed good physical mouse control on LAN.
  This does not yet isolate restart from fullscreen initialization as the
  trigger. Windowed transitions and repeated game/reconnect cycles still need
  regression coverage before declaring the snap-back permanently resolved.

Synthetic count preservation, physical feel and input-to-photon latency are
separate results. The fixture's animation rate is not a graphics benchmark.

## Source transition regression - 2026-10-22

The later TF2 investigation reproduced a second, independent problem. Steam
sniper supplies SDL 3.4.16 even when the system SDL is newer. That library can
cache Xwayland's absolute master-pointer axis mode and interpret subsequent
relative counts as differences between deltas. A captured, invisible pointer
can therefore coexist with a camera that repeatedly returns toward its start.
See [SDL's upstream correction](https://github.com/libsdl-org/SDL/pull/16267)
and [Steam Runtime's TF2 report](https://github.com/ValveSoftware/steam-runtime/issues/857).

FNRDP avoids that source transition itself. While the authenticated compositor
position reader is available, it converts RDP desktop targets to relative
fake-input movement using the current logical cursor coordinates. A Wayland
round trip orders earlier input before the position query, including application
warps. Captured camera packets continue forwarding their original relative
counts. Stale absolute positioning is ignored while the compositor reports a
lock, while button transitions still reach the application. Older or unsupported
adapters retain ordinary absolute desktop input.

The existing user-session extension supplies only a typed position getter.
Rust owns the bounded read-only request/reply protocol and coordinate conversion.
The endpoint checks the reader UID, has mode 0600, accepts no injection commands,
and removes its last-reader resources. No position polling runs without input,
and no observer remains when the last authenticated desktop reader disconnects.
There is no root mouse service, game patch, preload or permanent Steam setting.

The temporary TF2 SDL override was removed. With its original Steam libraries
and empty launch options, the user confirmed normal lock/camera movement and
confirmed it again after an RDP reconnect. These physical checks are separate
from the exact-count VM regression below. See the
[detailed record](../../artifacts/mouse-source-2026-10-22/README.md).

### SDL compatibility fixture

`source_motion.rs` builds against the optional system SDL2 ABI and OpenGL. It
can exercise classic SDL2 or SDL2-compat/SDL3 without hooking any game. Its
private control socket must be a new path owned by the test user. Examples:

```sh
./build-mouse-lab/fnrdp-source-motion "$XDG_RUNTIME_DIR/source-motion.sock" --released
./build-mouse-lab/fnrdp-source-motion --ctl "$XDG_RUNTIME_DIR/source-motion.sock" mode raw
./build-mouse-lab/fnrdp-source-motion --ctl "$XDG_RUNTIME_DIR/source-motion.sock" reset
./build-mouse-lab/fnrdp-source-motion --ctl "$XDG_RUNTIME_DIR/source-motion.sock" verify 360 -120
```

Modes are `raw`, `events`, `recenter`, `warp` and `released`. Reports retain
both net counts and total travel so cancellation is distinguishable from no
input. `relativeRequested` is the application's request, not proof that the
compositor/client confirmed capture; inspect that separately.

Compile `wayland_motion.rs` with `rustc --edition=2024`. It injects only into
the explicitly named owned compositor. `--position X Y`/`--click X Y` model the
old absolute path; `--relative-position X Y`/`--relative-click X Y` exercise the
new position-reader path. `--hold SECONDS` keeps a synthetic pointer present on
an otherwise pointer-less headless compositor, avoiding device-lifetime changes
inside a count sample. The default sends exactly 120 reports of (3,-1).

The fixture's `--stress SOCKET INJECTOR WAYLAND_SOCKET ROUNDS` includes absolute
positioning as a control. `--stress-native` uses relative positioning, including
focus, minimize/restore, fullscreen and release/relock cycles. Keep physical
input untouched during exact-count checks. The simple legacy `warp` mode is a
diagnostic model and is not yet qualified as a universal legacy-game test.

The earlier WAN sample showed about 132 ms ping, 6 ms encode, 12 ms decode and
0.1 ms decoder queue. Full input-to-photon latency has not been measured.

HL2's legacy `m_rawinput 0` mode did not request a compositor pointer lock.
With `m_rawinput 1`, automatic lock, camera motion, Escape release/relock,
Win+Alt+M and reconnect were exercised on Acer to shy-pc. The user confirmed
camera control and later reported smooth motion and good picture quality in
the busy fire scene after the graphics/transport changes below.

Blender 5.2 was installed as a user Flatpak through App Center. Its Wayland
walk-navigation mode requested a real lock. Synthetic native client motion,
Win+Alt+M release, Escape/relock and disconnect release passed. This is
separate from physical-device feel, which still needs user confirmation.

The earlier UDP saturation disconnect led to production fixes: retain an
encrypted batch under backpressure, enlarge per-socket burst buffers, preserve
a full 256-packet selective ACK history, drain channel messages by byte budget,
and parse a larger bounded decrypted burst without repeatedly moving its tail.
H.264 hardware encoding now tries bounded VBR to reduce busy-scene frame bursts,
with the same hardware's constant-quality mode retained as a fallback.
Frame tracing no longer logs every ordinary UDP fragment unless
`FNRDP_PACKET_TRACE=1` is also selected.

See [the game-input test record](../../artifacts/game-input-2026-10-21/README.md)
for measurements, residual timing tails and application coverage. No crash dump
was recorded for the earlier exits, so those must not be described as proven
client crashes. The input fixture itself does not modify production transport.
