# Enabled live-ISO host bootstrap - 2026-10-26

## Confirmed cause

The freshly booted live session at 192.168.0.37 had fnrdp 2026.10-6. The account
discovery service was enabled and the fluff account's default mode was TLS.
Nevertheless, systemd repeatedly failed with status 226/NAMESPACE because the
unit declared ReadWritePaths=/etc/fnrdp-host and that directory did not exist.
FNRDP's code to create the directory never ran. The shared router was active,
but no account worker started, so System Settings correctly reported hosting off.

The package's post-install initialization was conditional on an already-existing
host directory. Manual enablement through the normal settings path created it;
the ISO's service enable link did not. The existing symlink in both the source
profile and generated root was verified. No ISO-specific initializer is needed.

## Package correction

- ConfigurationDirectory=fnrdp-host and ConfigurationDirectoryMode=0700 make
  systemd create the root-owned configuration directory before sandbox setup.
- ExecStartPre runs the existing idempotent Rust login-hook initializer. A narrow
  writable exception for /etc/pam.d/system-login permits only the existing hook
  update under the service's otherwise read-only system filesystem sandbox.
- The account manager's existing identity maintenance generates the machine's
  TLS identity at runtime and preserves healthy existing certificates. No private
  key or certificate is baked into the ISO, and the unit is not newly enabled
  on normal installations by this change.

## Live verification

Started the corrected unit while the directory was still absent; systemd created
it and the account manager, router, fluff worker and guard became active. This
first check used the stock 2026.10-6 application with only the unit corrected.

Then installed the complete 2026.11-1 candidate, removed the temporary local
unit override after confirming it matched the packaged unit, and restarted from
/usr/lib/systemd/system/fnrdp-host.service. The packaged unit reports active,
enabled, zero automatic restarts, and a 0700 root:root configuration directory.
The account settings report mode=tls, active=true, hosting=true. Package
verification reports 63 files and zero altered files. systemd-analyze verify
reports no unit errors. Normal installation warnings about absent repository
databases in the live session did not prevent the local package upgrade.

An isolated updated FNRDP client then authenticated with the live Linux account,
connected successfully and received a decoded 800x800 AVC420 desktop. It closed
cleanly; all host services remained active and settings still reported hosting
on. The public certificate fingerprint was checked over SSH before the test.
See connection.json and final-status.txt. This is a running-live-overlay test,
not a boot of a newly rebuilt ISO or a separate clean installed system.

The existing ISO image and its bundled 2026.10-6 package remain unchanged. A
future ISO build must consume the corrected FNRDP package; its existing service
enable link is already sufficient. Installing the candidate into the running
live overlay does not modify the ISO image on disk.
