# Building and packaging FNRDP

FNRDP targets Fluff Linux / Arch Linux. Build natively on the intended architecture: **x86_64** or **aarch64**.

## Dependencies

The build uses Qt 6.8 or later, system FreeRDP 3.32 or later, libei 1.6 or later, and a current Rust toolchain. FNRDP Host targets Plasma 6.8 or later on Wayland.

```sh
sudo pacman -S --needed base-devel rust cmake git pkgconf extra-cmake-modules \
  qt6-base qt6-declarative qt6-wayland layer-shell-qt kirigami \
  qqc2-desktop-style breeze-icons kwayland libkscreen openssl dbus \
  libpng json-c freerdp ffmpeg fuse3 libpulse cups ghostscript \
  gstreamer gst-plugins-base gst-plugin-pipewire libpipewire \
  kcmutils ki18n kcoreaddons kio kguiaddons pam polkit acl \
  libxkbcommon libxcvt libglvnd mesa libva libei util-linux \
  shared-mime-info desktop-file-utils
```

KWallet is optional. Install `kwallet` to use the system wallet. The application also supports an encrypted fallback vault protected by a master password.

## Compile and check

```sh
git clone https://github.com/FluffNet/FNRDP.git
cd FNRDP
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr
cmake --build build --parallel "$(nproc)"
ctest --test-dir build --output-on-failure
```

Run the client with `./build/fnrdp`. The host, settings module and system helpers need the packaged system integration to operate normally.

## Stage a package

From the repository root:

```sh
make fakeroot
make check
```

`make fakeroot` builds a Release configuration and creates a fresh `fakeroot/` containing the client, host, KDE settings module, runtime integration, PAM configuration, translations, `.PKGINFO` and `.INSTALL`. It does not require root, install the application or create an archive. An existing staging tree is preserved under the build directory.

The package metadata comes from `.PKGINFO`; staging updates its architecture, installed size and build date. `SOURCE_DATE_EPOCH` can set a reproducible build date. Use `JOBS=2` to reduce parallel build memory use or `BUILD_DIR=build-release` to choose another build directory.

For version 2026.12-3, create an Arch package from the staged tree:

```sh
fakeroot sh -c 'cd fakeroot && bsdtar --zstd -cf "../fnrdp-2026.12-3-$(uname -m).pkg.tar.zst" .PKGINFO .INSTALL usr etc'
```

Include both `usr` and `etc`: the PAM configuration is required for host authentication.

Install the resulting package with `sudo pacman -U ./fnrdp-2026.12-3-x86_64.pkg.tar.zst`, substituting the architecture you built. The package provides `krdp`, conflicts with KRDP, and declares replacement metadata for Remmina and KRDP.

An upgrade restarts active FNRDP host processes, ending inbound RDP connections. It preserves account settings, boot enablement and retained desktop applications. Inactive hosts remain stopped.

## Further checks

See [development and integration checks](DEVELOPMENT.md) for UI captures, clipboard tests, authentication checks and live connection exercises. Hardware, network and physical-input behavior require matching systems; passing unit tests alone does not establish that coverage.
