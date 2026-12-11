#!/bin/bash
set -eu
# VM-only test fixture. Requires root, ip, iw, hostapd, wpa_supplicant,
# dbus-daemon and mac80211_hwsim. Do not use on a personal workstation.
# Build network_scans.rs to /tmp/fnrdp-radio-integration first.
host=$(realpath "${1:?Pass the candidate fnrdp-host path}")
base=/run/fnrdp-radio-qa
ns=fnrdp-radio-qa
[ ! -e "$base" ] && [ ! -e /run/fnrdp-network ]
[ ! -e "/var/run/netns/$ns" ]
[ ! -d /sys/module/mac80211_hwsim ]
for phy in /sys/class/ieee80211/*; do
  [ ! -e "$phy" ] || { echo 'Use a VM without existing Wi-Fi radios.' >&2; exit 1; }
done
mkdir -m 700 "$base" /run/fnrdp-network
cleanup() {
  set +e
  cp "$base/ap.log" /tmp/fnrdp-radio-ap.log 2>/dev/null
  cp "$base/wpa.log" /tmp/fnrdp-radio-wpa.log 2>/dev/null
  for p in $(ip netns pids "$ns" 2>/dev/null); do kill "$p" 2>/dev/null; done
  sleep 0.2
  for p in $(ip netns pids "$ns" 2>/dev/null); do kill -9 "$p" 2>/dev/null; done
  ip netns del "$ns" 2>/dev/null
  modprobe -r mac80211_hwsim
  rm -rf "$base" /run/fnrdp-network
}
trap cleanup EXIT INT TERM
ip netns add "$ns"
modprobe mac80211_hwsim radios=3
for phy in /sys/class/ieee80211/*; do iw phy "${phy##*/}" set netns name "$ns"; done
ip netns exec "$ns" bash -c 'i=0; for n in /sys/class/net/*; do [ -d "$n/wireless" ] || continue; n=${n##*/}; ip link set "$n" down; ip link set "$n" name "fnqa$i"; i=$((i+1)); done; ip link set lo up'
cat > "$base/ap.conf" <<EOF
interface=fnqa0
driver=nl80211
ssid=FNRDP-isolated-radio-QA
hw_mode=g
channel=1
EOF
for i in 1 2; do cat > "$base/sta$i.conf" <<EOF
ctrl_interface=/run/wpa_supplicant
network={
ssid="FNRDP-isolated-radio-QA"
key_mgmt=NONE
scan_freq=2412
id_str="fnrdp-qa-$i"
bgscan="simple:$((20+i*10)):-70:86400"
}
EOF
done
cat > "$base/bus.conf" <<EOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>system</type><listen>unix:path=$base/bus</listen><auth>EXTERNAL</auth><policy context="default"><allow own="*"/><allow send_destination="*" eavesdrop="true"/><allow receive_sender="*" eavesdrop="true"/></policy></busconfig>
EOF
ip netns exec "$ns" dbus-daemon --config-file="$base/bus.conf" --fork --nopidfile
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$base/bus"
ip netns exec "$ns" hostapd "$base/ap.conf" > "$base/ap.log" 2>&1 &
ip netns exec "$ns" wpa_supplicant -u -g /run/fnrdp-radio-qa/global -Dnl80211 -i fnqa1 -c "$base/sta1.conf" -N -Dnl80211 -i fnqa2 -c "$base/sta2.conf" > "$base/wpa.log" 2>&1 &
for i in $(seq 1 100); do
 if ip netns exec "$ns" wpa_cli -i fnqa1 status | grep -q wpa_state=COMPLETED && ip netns exec "$ns" wpa_cli -i fnqa2 status | grep -q wpa_state=COMPLETED; then break; fi
 sleep 0.1
done
ip netns exec "$ns" wpa_cli -i fnqa1 status
ip netns exec "$ns" wpa_cli -i fnqa2 status
set +e
ip netns exec "$ns" /tmp/fnrdp-radio-integration "$host"
result=$?
if [ "$result" != 0 ]; then
 ip netns exec "$ns" wpa_cli -g "$base/global" interface
 ip netns exec "$ns" wpa_cli -i fnqa2 status
 ip netns exec "$ns" wpa_cli -i fnqa2 list_networks
 ip netns exec "$ns" iw dev
fi
exit "$result"
