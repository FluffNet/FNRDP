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
