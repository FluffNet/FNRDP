# Historical isolated KRDP candidate installation

Recorded earlier on 2026-10-14. Host: `192.168.0.24`, graphical user `user`, UID 1001. This describes the earlier isolated KRDP 6.7.91 / Plasma 6.8 Beta 2 experiment. It has been superseded by the user-authorized [matching full-system upgrade](KRDP-PLASMA-6.8-VM.md). The active service now uses system packages; runtime and backup directories below are retained as historical evidence. Present-tense descriptions and rollback steps below apply to that previous stage only.

## Installed runtime

`/home/user/FNRDP-KRDP-6.8-test-2026-10-14/runtime` contains the official signed Arch KRDP/KPipeWire 6.7.91 packages and Qt 6.12 base, Wayland, declarative, SVG and shader-tools packages. The VM's existing trusted Arch keyring verified every signature. Original KRDP 6.7.5 and its signature are retained under the adjacent `packages` directory. Package SHA-256 values and server logs are retained beside them.

The existing `app-org.kde.krdpserver.service` has one added user override:

`/home/user/.config/systemd/user/app-org.kde.krdpserver.service.d/20-fnrdp-krdp-6.8.conf`

It starts the isolated binary with that runtime's library and Qt plugin paths. The final command has no temporary account, virtual-monitor or backend override. The original system-user/PAM configuration and certificate paths remain in `krdpserverrc`. A 15-second stop timeout bounds the observed shutdown stalls; reaching that limit forces a stop and is not a successful graceful-shutdown result.

The hidden daemon desktop file at `/home/user/.local/share/applications/org.kde.krdpserver.desktop` uses the installed runtime's executable path and the upstream declared Wayland interfaces. This path match is necessary for KWin to expose the direct Plasma capture interface. No interfaces beyond the upstream declaration were added.

The system package database still contains KRDP/KPipeWire/KWin/desktop-portal 6.7.5 and Qt 6.11.2. Only this service uses the isolated candidate runtime. A full system upgrade was rejected by automatic approval review as broader than installing KRDP and its required dependencies; it was not applied. These results do not certify a full Plasma 6.8 installation.

## Verify the active version

Inspect the service's `MainPID` and `/proc/<PID>/exe` to confirm the isolated binary. For the version command, use its own runtime libraries:

```sh
task_runtime=/home/user/FNRDP-KRDP-6.8-test-2026-10-14/runtime
LD_LIBRARY_PATH="$task_runtime/usr/lib" QT_PLUGIN_PATH="$task_runtime/usr/lib/qt6/plugins" QT_QPA_PLATFORM=offscreen "$task_runtime/usr/bin/krdpserver" --version
```

## Roll back

Disconnect active RDP clients first. Remove only the added `20-fnrdp-krdp-6.8.conf` service override. Restore the original user desktop file from `backup/org.kde.krdpserver.desktop` if that backup exists; otherwise remove the added user desktop file so KDE uses the original system entry. Then refresh KDE's desktop cache, reload the user service manager and restart KRDP:

```sh
kbuildsycoca6 --noincremental
systemctl --user daemon-reload
systemctl --user restart app-org.kde.krdpserver.service
```

The original system packages and service are intact. Keep the candidate runtime and test evidence until the matching Plasma 6.8 comparison is complete.
