# Matching Plasma 6.8 stack on the KRDP test VM

Recorded 2026-10-14. Host: `192.168.0.24`, graphical user `user`, UID 1001.

The user authorized upgrading the whole VM. A full pacman transaction (441 package entries) completed with normal trusted-keyring verification, followed by a successful VM reboot. The kernel is 7.2.10-arch1-1. This is the matching **Plasma 6.8 Beta 2 / 6.7.91-1** stack available in the repositories during installation.

| Component | Installed and active |
| --- | --- |
| KRDP, KWin, KPipeWire | 6.7.91-1 |
| Plasma Workspace, Desktop and login manager | 6.7.91-1 |
| KDE desktop portal | 6.7.91-1 |
| Qt | 6.12.0 |
| KDE Frameworks | 6.31.0 |
| Server FreeRDP | 3.32.2 |
| PipeWire / libei | 1.6.9 / 1.6.0 |

KWin's live support information reports 6.7.91 and Qt 6.12.0. KRDP runs from `/usr/bin/krdpserver`, with system Qt/KPipeWire/FreeRDP libraries. The portal runs from `/usr/lib/xdg-desktop-portal-kde`. The earlier isolated executable/library override and user desktop metadata override were removed after backup.

The official `kde-unstable`, `core-testing`, `extra-testing` and `multilib-testing` repositories are enabled ahead of the stable repositories. Existing FluffNet configuration is preserved. Temporary download parallelism and the original Arch mirror list were restored. Ancillary `kgamma` and `wacomtablet` remain at 6.7.5-1 because there are no beta packages for them in kde-unstable; this was a full system transaction, not a partial core-stack upgrade.

## Final service and desktop

The original system service and `krdpserverrc` certificate/system-user/PAM settings are used. No temporary RDP account, `--plasma`, virtual-monitor or isolated-library flags remain. The only retained addition is:

`~/.config/systemd/user/app-org.kde.krdpserver.service.d/90-fnrdp-stop-timeout.conf`

```ini
[Service]
TimeoutStopSec=15
```

This bounds observed stop stalls. Reaching the limit forces termination and counts as a failed graceful stop. Four of six ordinary post-session stops timed out; two completed in 29 and 93 ms. A separate harness-reset restart also timed out.

The one-time login-manager setting was removed after reboot. The physical output is restored to 1920 x 1080, position 0,0, scale 100%; disposable QML fixtures and virtual outputs are closed. The full comparison used the unchanged FNRDP 2026.10-20 client on `192.168.0.93`. FNRDP 2026.10-21 added negotiated authentication to connection information. The installed 2026.10-22 fullscreen fitting fix subsequently passed KRDP resolution/scaling and Windows regression checks, and is left connected normally with explicit certificate approval. See the [fullscreen follow-up](FULLSCREEN-FIT-2026-10-14.md).

## Saved state and reproduction

Evidence and backups are retained under:

`/home/user/FNRDP-Plasma-6.8-test-2026-10-14`

The backup includes original package/explicit-package manifests, package-manager configuration, KRDP settings, login-manager settings and the prior isolated-service metadata. Protected configuration archives remain private on the VM. These are package/configuration backups, not a hypervisor snapshot. Full rollback would require the previous coherent package versions and another desktop restart; removing the timeout override alone does not downgrade the system.

The earlier isolated runtime is retained under `/home/user/FNRDP-KRDP-6.8-test-2026-10-14` as historical evidence. Its rollback procedure applies only to that previous experiment.

See [results and photos](../krdp.md) and [JSON baseline](../tests/baselines/krdp-plasma-6.8-beta2.json). Test helpers are Rust and fixtures/report rendering are Qt/QML. No new C++ or Python implementation was introduced.
