#!/bin/sh
set -eu
trap '/usr/bin/fnrdp-host --restore-local-desktop' EXIT
for i in $(seq 1 20); do
    dbus-update-activation-environment --systemd WAYLAND_DISPLAY= DISPLAY= XAUTHORITY= XDG_SESSION_ID=36 XDG_VTNR=3
    env -u WAYLAND_DISPLAY -u DISPLAY -u XAUTHORITY /usr/bin/fnrdp-host --restore-local-desktop
    env_now=$(systemctl --user show-environment)
    printf '%s\n' "$env_now" | rg '^WAYLAND_DISPLAY=wayland-1$' >/dev/null
    printf '%s\n' "$env_now" | rg '^DISPLAY=:0$' >/dev/null
    printf '%s\n' "$env_now" | rg '^XDG_SESSION_ID=1$' >/dev/null
    printf 'Restoration cycle %s passed\n' "$i"
done
