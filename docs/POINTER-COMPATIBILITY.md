# Pointer observer compatibility

FNRDP 2026.12-2 discovers the compositor interfaces it uses at runtime. It does
not require the running KWin version to equal a build-time version string.
Compatible KWin updates do not require rebuilding this adapter.

The Qt/QML bridge no longer includes KWin headers or links against libkwin.
It discovers the server's Display and Seat through Qt object metadata and calls
seven resolved, out-of-line interfaces. In particular, it does not compile in
the offsets of WaylandServer's display/seat or InputRedirection's pointer and
position members. Cursor position comes from the exported static effect accessor.
The observer itself continues to use libwayland's protocol logger. It does not
intercept or inject input.

Compatibility requires the exported accessor signatures, Qt ABI, object metadata
and Wayland behavior used here to remain compatible. Symbol availability is not
a guarantee against an upstream change to a function's semantics or its return
type. If those interfaces fundamentally change, the binding must be updated.
Missing symbols or required QObject interfaces produce an explicit diagnostic;
there is no version blacklist or unconditional acceptance of arbitrary code.
The Rust resolver validates the complete accessor set before any call is made.

Tests cover missing accessors, protocol lock/unlock, resource destruction,
observer cleanup and bounded position replies. The live test also needs to check
lock acquisition, game movement, release and reacquisition through an RDP client.

## Live update loading

Qt keeps registered QML types after a script is retired. Loading another copy
of the same adapter from a different path must not register its type again in
a protected module. A process-wide Qt registration marker makes that operation
idempotent across separate plugin copies.

A failed QML import can remain registered as a loaded KWin script despite never
creating its observer socket. The host now tries the existing socket first and
retires/reloads an inactive script only when that connection fails. A healthy
observer is reused.

On shy-pc's existing KWin 6.8.4 process, the first import was available; a
concurrent observer was explicitly refused because the display already had an
owner. After retiring that observer, importing a copy from another path was
available without a protected-module registration error. The three host reader
regressions passed. This loading fix still requires installation and a complete
RDP game capture/release test.

The reader also gives asynchronous script startup one second before attempting
to reload it. Previously, an immediate first poll could retire a script before
its QML initialization completed. The isolated delayed-start regression observes
two startup markers without this grace period and one with it.

Run `cmake --build build --target check_pointer_adapter` for the opt-in isolated
lifecycle suite. It uses a private virtual KWin and D-Bus session and does not
open RDP or modify production services. It covers two package paths, bounded
position queries, last-reader teardown, failed-import recovery, healthy observer
reuse, observer-loss recovery and delayed QML initialization. See
[the test instructions](../tests/pointer-adapter/README.md).
