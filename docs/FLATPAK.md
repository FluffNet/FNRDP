# Flatpak preparation

FNRDP keeps application policy in Rust and uses libraries from the target
system or Flatpak runtime. Cargo has no third-party dependencies and both CMake
and tests use `--locked --offline`. A Flatpak must build against its SDK; it must
not copy the Arch-linked executable or open host libraries from `/usr`.

The installed KDE 6.11 runtime on the development VM was inspected during this
refactor. It includes Qt 6.11.2, OpenSSL and KF6 Wallet. It does not include
FreeRDP, json-c, libkscreen or KWaylandClient. Build those missing dependencies
as pinned, checksum-verified manifest modules against the matching KDE SDK;
include FreeRDP's desired channel plugins and image/audio dependencies, system
libpng and libdbus. Enable
the matching Rust SDK extension only at build time. Hostname resolution uses
system DNS and a built-in Rust RFC 1002 NetBIOS fallback for short Windows LAN
names. This fallback sends UDP queries to port 137 on each active IPv4 broadcast
interface, with three retries and a three-second budget after DNS fails. It
checks transaction IDs, answer names/types and packet bounds. Neither Samba nor
a host lookup executable is required. Grant `--share=network`, already needed
for RDP; no host-process or extra D-Bus permission is needed for name lookup.
Broadcast discovery requires a reachable LAN and Windows NetBIOS name service;
routed VPN names should use DNS or an IP address when broadcasts are not carried.

## Storage and service access

Rust reads config/data directories from the XDG environment; Qt supplies GUI
clipboard/runtime metadata. The Flatpak environment therefore puts `FNRDP/fnrdp.conf`, `FNRDP/credentials.vault`
and runtime clipboard aliases in the app's own XDG locations. Do not grant
access to host wallet files or share the native application's configuration.
Rust calls the KWallet service through system libdbus; no KF6 Wallet build dependency is needed. Permit only
`org.kde.kwalletd6` when using the KDE 6 wallet; an absent or inaccessible service
falls back to the existing master-password vault. No entire session-bus access
is needed. libkscreen's backend service may require a specific talk-name grant;
audit it in the chosen runtime rather than granting the complete bus.

Focused-session Wi-Fi discovery is optional. A Flatpak client would need only
`--system-talk-name=com.flufflinux.FNRDP.Network` and the native on-demand
`fnrdp-network.service` installed on the host. It must not run wpa_cli, elevate
the client, grant the entire system bus or require the FNRDP RDP host to be
enabled. Without that service or permission, connections continue normally.
The native package's scan-policy tests do not certify a Flatpak build.

Use Qt's native, portal-backed file/folder dialogs for `.rdp` files and shared
folders. Folder URLs go through `QUrl::toLocalFile`, including encoded spaces,
Unicode and document-portal paths. Rust accepts granted local paths and never
constructs a host home directory. GitHub opens through Qt's native URL API.

Start with Wayland, fallback X11, network, OpenGL and audio access. Printing and
smart cards require their CUPS/PCSC sockets and matching FreeRDP plugins when
those features are shipped. Keep filesystem access limited to paths granted
through portals rather than adding `home` or `host` permission.

## Keyboard shortcut forwarding

Shortcut capture uses `zwp_keyboard_shortcuts_inhibit_manager_v1` on Qt's own
Wayland connection, for the focused remote window and seat. QML accepts
shortcut-override events only on the focused remote surface, so Qt does not
consume those keys for its own application shortcuts. Local dialogs and other
applications retain normal shortcut behavior. An explicit opt-out is persisted
and takes effect without reconnecting.

Grant `--socket=wayland` and, for X11 fallback, `--socket=fallback-x11`. This
feature needs no KWin D-Bus permission, input-device access, global host rules,
host process execution or privileged helper. The Rust uinput fixture under
`tests/live/` is only an external QA tool and must not be bundled or required
by the application. Link libwayland-client from the matching SDK/runtime and
verify Qt's native interface and surface getter in that exact runtime.

The compositor may reserve an emergency escape shortcut and can deactivate
the inhibitor. FNRDP must respect that decision. A literal guarantee of every
possible host shortcut on every compositor would contradict the protocol.
Retest native Alt+Tab, Meta, Alt+F4, modifier combinations, focus transitions,
opt-out, multiple windows and disconnect from the finished Flatpak; the native
Arch build alone does not certify a Flatpak build. [Wayland protocol](https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/main/unstable/keyboard-shortcuts-inhibit/keyboard-shortcuts-inhibit-unstable-v1.xml),
[Flatpak socket permissions](https://docs.flatpak.org/en/latest/sandbox-permissions.html).

## File clipboard release requirement

Text and image clipboard use Qt/Wayland clipboard APIs. Outgoing files and
copy-on-drop still require access to the copied source: a host-only URL is not
a sandbox grant. Validate desktop file-transfer portal integration for Dolphin
clipboard and drag/drop before promising those features in a Flatpak.

Incoming file clipboard currently streams through FreeRDP's read-only FUSE
filesystem. FUSE mounting and making that mount visible to host Dolphin remain
an unresolved Flatpak packaging requirement. A `/dev/fuse` permission alone
must not be treated as proof that mounting and host visibility work. This may
need a portal-backed transfer service or an alternate on-demand staging path.
The native path now keeps bounded open-file aliases in a private runtime folder,
falling back to the sandbox temporary directory when needed. These `/proc/self/fd`
aliases protect readable files from source renames; they do not grant access to
host-only paths, solve FUSE mount visibility, or replace the document portal.
A one-shot PNG-file fallback requires negotiated file clipboard support and
an explicit rejection of the current image formats. It cannot add missing
image/file support to a text-only server.
The native Arch build retains its tested streaming implementation. A Flatpak
release must test bidirectional small/large files, progress, cancellation,
folders, and dragging in its actual sandbox.

## Validation before distribution

Build offline after fetching pinned source modules. Test wallet present,
wallet denied, vault create/restart/unlock, portal file/folder paths, persisted
settings and certificates, DNS/NetBIOS, keyboard and clipboard, audio/devices,
all-monitor placement/hotplug and a single taskbar entry. Inspect filtered D-Bus
traffic and missing shared libraries/plugins. This document is preparation,
not a claim that a distributable Flatpak has passed those tests.

References: [Qt runtimes](https://docs.flatpak.org/en/latest/qt.html),
[sandbox permissions](https://docs.flatpak.org/en/latest/sandbox-permissions.html),
[document portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Documents.html).

The built-in resolver was also run inside the development VM's actual
Freedesktop SDK 25.08 sandbox with shared networking and no `nmblookup` present:
Windows LAN-name discovery, ordinary DNS, IPv6 literals and custom ports passed.
With network access denied it returned only the ordinary connection error.
This validates the lookup path; it is not a full FNRDP Flatpak release test.
