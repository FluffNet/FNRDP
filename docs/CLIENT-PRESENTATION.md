# Client presentation in 2027.1-1

## Separate KDE taskbar entries

On first normal client start in KDE, FNRDP adds only its own desktop/app ID to
the task manager's no-grouping lists. Different connections are then directly
clickable instead of sharing a grouped task. Global grouping and all existing
exceptions remain unchanged. This uses Plasma's scripting API through the
existing system busctl tool. It introduces no package dependency and preserves
the application's standard identity, icon, pinned launcher and settings paths.
The small JavaScript file is an adapter for Plasma's JavaScript-only config API;
the startup, desktop detection, bounded IPC, success validation and state are Rust.

The operation runs once, asynchronously, with a three-second D-Bus timeout.
A marker under XDG_STATE_HOME/FNRDP is written only after the live task-manager
widgets confirm the setting. Missing Plasma or task managers are non-fatal and
can be retried on another launch. Test fixtures and host login rendering skip
setup. Other desktop environments are untouched.

This is a saved KDE preference, not a new window protocol. Once configured,
users can change the taskbar grouping again themselves; subsequent FNRDP
launches and updates do not keep overwriting that choice. A newly added panel
can be configured from its own task-manager menu. FNRDP does not disable
grouping globally or generate transient desktop files.

The ARM VM's two existing connections (dev-pc and shy-pc) were verified as two
separate task entries, each with its own window ID, while both original client
processes stayed running.

## Loading indicator

Connection/reconnection and password-derivation dialogs use the same rounded
arc design as Fluffinstall: a three-pixel stroke spanning 1.45 pi radians,
rotating once every 900 ms. FNRDP uses the current theme accent color. The arc
is painted once; normal animation rotates the scene-graph item rather than
repainting the Canvas each tick.

The existing update limit of at most 60 changes per second remains. Hidden,
minimized, stopped and closed indicators pause, and restoration starts a new
timeline instead of replaying missed frames. Existing reduced-animation support
is retained. The loading-animation integration test checks the revised cadence
and pause/resume behavior.

## ARM verification

Built the client-only target on the ARM VM against Qt 6.12.1 / KWin 6.8.4.
The updated client completed the existing loading-animation regression with
116 updates over 2772 ms, a shortest interval of 17 ms, and all hidden/stopped/
resume checks passing. An offscreen capture confirmed the rounded arc rendering;
this is a synthetic UI test, not a claim about physical display smoothness.

A normal client boot with KDE and an isolated XDG_STATE_HOME executed the real
Plasma setup and wrote its success marker only after confirmation. Earlier
inspection of the live Plasma task model showed the two ARM connections as
separate, non-groupable entries with different window IDs. Both original client
processes remained running. The new binary is installed on ARM; existing
processes retain their old executable until the user reopens those clients.
