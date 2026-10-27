# Red close icons - 2026-10-27

The shared button content now uses a bundled red SVG for window-close and
dialog-close icons. The installed icon theme rendered its monochrome icon in
the normal text color even with an explicit red color binding. The bundled SVG
preserves the requested red appearance across themes. Header close buttons and
the connection-bar disconnect icon share this behavior.

The release build and Hebrew password capture scenario passed. The screenshot
was visually checked for the red X and the LTR password field. Strict checks
passed for all 98 catalogs. This change adds no translated text or Rust logic.

The final identical package was installed on dev-vm and shy-pc, with all 129
payload hashes and root owners checked. Host services remain active with TLS
hosting enabled. The normal shy-pc FNRDP window was restarted.

- [Hebrew sign-in with red X](hebrew-sign-in.png)
- [dev-vm verification](dev-vm-install.json)
- [shy-pc verification](shy-pc-install.json)
- [Payload manifest](package-manifest.json) and [package checksum](package.sha256)
