# Saved-connection remove icons - 2026-10-27

Reverted the mistaken window-close icon change. Only saved-connection history
remove buttons use the bundled red SVG. Shared dialog and connection-bar close
icons have their original styling. No removal logic or translations changed.

The release build and credential capture passed. History rendering was captured
with sample data in an isolated embedded-popup fixture because the native popup
closed before automated capture. Production popup behavior and the fixture
source were restored before the final build and packaging. The resulting sample
history contained seven entries after removing dev-vm. The fixture's combined
history/account assertion did not pass, so this is not recorded as a full
history integration-test pass.

The same final package was installed on dev-vm and shy-pc, with all 129 payload
hashes and root owners verified and host services active. The normal shy-pc
client was restarted. Strict translation checks pass for all 98 catalogs.

- [Correct red history remove icons](computer-history.png)
- [Restored dialog close icon](client-sign-in.png)
- [dev-vm verification](dev-vm-install.json)
- [shy-pc verification](shy-pc-install.json)
- [Payload manifest](package-manifest.json) and [package checksum](package.sha256)
