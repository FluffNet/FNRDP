<p align="center">
  <img src="packaging/com.flufflinux.FNRDP.svg" width="104" height="104" alt="">
</p>

<h1 align="center">FNRDP</h1>

<p align="center"><strong>Remote desktop for Fluff Linux and KDE Plasma</strong></p>

<p align="center">
  <a href="#getting-started">Getting started</a> &nbsp; | &nbsp;
  <a href="#host-your-fluff-linux-desktop">Hosting</a> &nbsp; | &nbsp;
  <a href="docs/BUILDING.md">Build from source</a> &nbsp; | &nbsp;
  <a href="https://github.com/FluffNet/FNRDP/issues">Report an issue</a>
</p>

Connect to a Windows PC or another Fluff Linux desktop, or host your own Plasma Wayland session. FNRDP follows your KDE theme and keeps your recent computers within reach from the taskbar.

> For the best Linux session compatibility, pair FNRDP Host with [FLLM - Fluff Linux Login Manager](https://github.com/FluffNet/FLLM).

<p align="center">
  <img src="docs/images/readme/connection.png" alt="FNRDP connection dialog in Breeze Dark with a red accent, ready to connect to an example computer named studio-pc" width="578">
</p>

## What you can do

- **Connect to Windows and Linux.** Use Windows Remote Desktop hosts or FNRDP Host, with automatic security negotiation and certificate verification.
- **Use your displays.** Run in a window or across multiple monitors, resize the remote desktop, and keep the connection controls within reach.
- **Share what you need.** Copy text, images and files, or redirect a local folder into the remote desktop.
- **Bring your devices.** Configure audio playback, microphone, printer and camera sharing where supported by both endpoints.
- **Keep your preferences.** Import and export `.rdp` files, remember connection settings, and optionally save passwords using KWallet or the encrypted fallback vault.
- **Return to your desktop.** FNRDP Host can start Plasma after a cold boot and retain the desktop between remote connections.

## Getting started

Install the `fnrdp` package from your configured Fluff Linux package source, or [build it from source](docs/BUILDING.md). If you already have a local package:

```sh
sudo pacman -U ./fnrdp-2026.12-3-x86_64.pkg.tar.zst
```

Replace the example filename with the package you downloaded for your architecture.

1. Open **FNRDP** from the application launcher.
2. Enter the remote computer's name or IP address and your user name.
3. Open **Show Options** to choose displays, shared resources and connection preferences.
4. Select **Connect**, verify the server certificate, and sign in.

The destination must have an RDP server enabled and reachable. FNRDP Host uses port **3389** by default.

To pin a computer, open the **Computer** dropdown and click the pin on the right. Right-click FNRDP in the Plasma taskbar to connect to a pinned or recent computer. Press **Esc** to cancel a pending connection.

## Make the session your own

Choose how the desktop uses your monitors, whether it follows the window size, and which resources travel with the connection.

![FNRDP display settings, including multi-monitor fullscreen and dynamic desktop resizing](docs/images/readme/display.png)

Audio, clipboard, keyboard shortcuts and device sharing are grouped under **Local Resources**. Enable only what you want to share. Some changes take effect after reconnecting.

![FNRDP Local Resources settings showing remote audio, clipboard, keyboard shortcuts, devices and shared-folder selection](docs/images/readme/resources.png)

*Captured on Fluff Linux with FNRDP 2027.1-1 (preview), Breeze Dark and a deep red accent.*

## Host your Fluff Linux desktop

FNRDP Host makes a Plasma Wayland desktop accessible from FNRDP, Windows Remote Desktop Connection (`mstsc`), and Microsoft's Windows App on macOS and iOS.

### Best paired with FLLM

For the best compatibility, pair **FNRDP Host** with [**FLLM - Fluff Linux Login Manager**](https://github.com/FluffNet/FLLM). This is the recommended pairing for starting a desktop remotely after boot, returning to that same desktop physically, and switching back to the login screen.

### Enable hosting

Open **System Settings → Remote Desktop**, enable hosting, and choose the authentication method for your account.

- **TLS + Linux account password** uses your current Linux password. A server-rendered sign-in screen is available for clients that do not send the credentials during connection setup.
- **NLA** is available as an optional enrollment mode. Update its enrollment after changing your account password externally.

The host can reuse an existing desktop or start a new Plasma session when one does not exist. Different local users can connect to their own desktops through the same RDP port.

### How sessions behave

| Action | Result |
| --- | --- |
| Disconnect the RDP client | The desktop and its applications remain available for a later login. |
| Sign in physically as the same user | The retained desktop returns to local use, and that user's RDP connection ends. |
| Choose **Switch User** during RDP | RDP disconnects and the desktop is preserved for later login. |
| Choose **Log Out** during RDP | KDE closes the desktop session, RDP disconnects, and the login screen returns. |
| Choose **Lock** during RDP | KDE locks the desktop while RDP stays connected. |

A temporary transport interruption can use bounded recovery. Deliberate logout, Switch User and physical takeover end the connection instead of automatically reconnecting it.

## Compatibility

| Component | Target environment |
| --- | --- |
| FNRDP client | Fluff Linux / Arch Linux with KDE; native builds for x86_64 and aarch64. |
| FNRDP Host | Plasma **6.8 or later**, Wayland, systemd/logind and PipeWire. FLLM is the recommended login manager. |
| Remote servers | Windows RDP hosts and FNRDP Host. Individual features depend on the server and system FreeRDP plugins. |
| Graphics and transport | Automatic codec selection, hardware acceleration where supported, and encrypted UDP with TCP fallback. |

Host support is under active development. Smart-card and serial/USB host integration are unfinished, and graphics/device support varies by system. Redirected cameras require applications with PipeWire camera support. See the [host compatibility and test report](fnrdp-host.md) for detailed coverage.

## Build and contribute

The project uses **Rust** for application logic and **QML** for the interface, with a small Qt/KDE integration layer. It uses system FreeRDP, Qt, KDE and FFmpeg libraries.

```sh
git clone https://github.com/FluffNet/FNRDP.git
cd FNRDP
make fakeroot
make check
```

Install the dependencies in the [build guide](docs/BUILDING.md) first. `make fakeroot` stages the client, host, settings module and package metadata under `fakeroot/` for packaging.

- [Build and package FNRDP](docs/BUILDING.md)
- [Development and integration checks](docs/DEVELOPMENT.md)
- [Host compatibility and test report](fnrdp-host.md)
- [Graphics policy](docs/2026.11-1.md)
- [KWin pointer compatibility](docs/POINTER-COMPATIBILITY.md)

When reporting a problem, include the FNRDP version, client and host platforms, relevant journal messages, and clear reproduction steps. Remove passwords and other private information from reports.

## License

FNRDP code is released under the [MIT license](LICENSE). The [app icon](packaging/com.flufflinux.FNRDP.svg) adapts KDE Breeze artwork under [LGPL 3.0 or later](packaging/COPYING-ICONS).
