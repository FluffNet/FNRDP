#!/bin/sh
set -eu
for i in 1 2 3; do
    systemctl restart fnrdp-host.service
    for unit in fnrdp-host fnrdp-router fnrdp-seat fnrdp-host@fluff fnrdp-host-guard@fluff; do
        ready=no
        for attempt in $(seq 1 40); do
            if systemctl is-active --quiet "$unit"; then ready=yes; break; fi
            sleep 0.25
        done
        [ "$ready" = yes ] || { printf 'Readiness failed: %s\n' "$unit"; exit 1; }
    done
    test -d /etc/fnrdp-host
    test -S /run/fnrdp-host-auth-fluff/auth.sock
    printf 'Service restart cycle %s passed\n' "$i"
done
sh /tmp/fnrdp-live37-local-stress.sh
pacman -Qkk fnrdp
systemctl --failed --no-pager
journalctl --since '10:13:00' -p err --no-pager
coredumpctl --since '10:13:00' --no-pager list || true
