# Pointer adapter loading regressions

These tests use a private D-Bus session, runtime directory and software-rendered
virtual KWin. They do not open RDP or modify the installed adapter, user settings,
production compositor or running host service. Evidence stays under `/tmp`.

Build the adapter with the normal project, then run on Linux:

```sh
cmake --build build --target check_pointer_adapter
```

Or compile and run the harness directly:

```sh
rustc --edition=2024 tests/pointer-adapter/regression.rs -o /tmp/fnrdp-pointer-regression
dbus-run-session -- /tmp/fnrdp-pointer-regression "$PWD/build/host-pointer"
```

The standalone adapter build directory is also accepted. Tests cover duplicate
package paths, cursor-position queries, last-reader cleanup, stale failed QML
imports, healthy-observer reuse, observer-loss recovery and delayed startup.
This validates adapter lifecycle, not physical mouse feel or the complete remote
game input path.
