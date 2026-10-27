# Password direction and technical values - 2026-10-27

Password fields keep LTR entry, left alignment and the reveal control on the
right in every interface language. The surrounding Hebrew interface remains
RTL. The shared client password component, host sign-in and host settings
password dialog all use the explicit direction boundary.

All 98 catalogs preserve English technical values and units, including ms,
KB/s, fps, Hz, bit depths, protocols, codecs, encoders and rendering backends.
Human-readable labels and explanations remain localized. RTL templates isolate
number-and-unit pairs and dimensions before inserting runtime data, preserving
both measurement order and literal hostnames or other diagnostic data.

Validation: strict coverage and technical-value checks passed for all 394
messages in 96 language catalogs and two regional variants. CTest passed both
translation and Rust suites. New Rust tests cover RTL measurements and unchanged
placeholder data. Password masking, reveal/hide, alignment and action placement
checks passed in Hebrew, English, German and Japanese. Host settings reported
zero layout failures. The Connection Information capture comes from a real RDP
connection to dev-vm; the sign-in captures use isolated UI fixtures with dummy
masked content.

The identical package was installed on dev-vm and shy-pc. All 129 payload hashes
and root owners match on both machines; all three host services are active and
TLS hosting is preserved. Pacman has no mtree for this package, so the explicit
payload manifest supplies the file verification. The normal shy-pc client was
restarted as PID 260637. The test VM remains skipped as requested.

- [Host sign-in](host-sign-in.png)
- [Client sign-in](client-sign-in.png)
- [Connection Information](connection-information.png)
- [dev-vm verification](dev-vm-install.json)
- [shy-pc verification](shy-pc-install.json)
- [Package manifest](package-manifest.json) and [checksum](package.sha256)
- [CTest results](ctest.log)
