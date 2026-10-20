#!/usr/bin/env bash
# Record the phone <-> camera Wi-Fi traffic with this laptop's Wi-Fi card in
# monitor mode (plan §10.5, pass 2). The X-T200's access point is open, so the
# frames are plaintext; decode them with tools/wifi_pcap_decode.py.
#
#   tools/wifi_capture.sh find-channel            # no root; prints the camera AP channel
#   sudo tools/wifi_capture.sh capture CHANNEL [OUT.pcap] [INTERFACE]
#
# While capturing, the laptop has no Wi-Fi connection (a wired one keeps working). Ctrl-C stops the capture;
# the card is always put back into managed mode and the previous connection is
# restored, even if something fails.
set -euo pipefail

first_wifi() { nmcli -t -f DEVICE,TYPE device | awk -F: '$2=="wifi"{print $1; exit}'; }

case "${1:-}" in
find-channel)
    iface="${2:-$(first_wifi)}"
    echo "Waiting for a FUJIFILM-* network on $iface (Ctrl-C to stop)."
    echo "Start Wi-Fi on the camera now, e.g. tap 'Import images selected on app' in Camera Remote."
    for _ in $(seq 1 60); do
        nmcli device wifi rescan ifname "$iface" >/dev/null 2>&1 || true
        line=$(nmcli -t -f SSID,CHAN,FREQ device wifi list ifname "$iface" 2>/dev/null | grep '^FUJIFILM-' | head -1 || true)
        if [[ -n "$line" ]]; then
            IFS=: read -r ssid chan freq <<<"$line"
            echo "Found $ssid on channel $chan ($freq)."
            echo "Next: sudo $0 capture $chan"
            exit 0
        fi
        sleep 2
    done
    echo "No FUJIFILM network seen in 2 minutes." >&2
    exit 1
    ;;
capture)
    chan="${2:?usage: sudo $0 capture CHANNEL [OUT.pcap] [INTERFACE]}"
    [[ $EUID -eq 0 ]] || { echo "capture needs root: sudo $0 capture $chan" >&2; exit 1; }
    out="${3:-captures/wifi/app/$(date +%Y%m%d-%H%M%S).pcap}"
    iface="${4:-$(first_wifi)}"
    owner="${SUDO_USER:-root}"
    prev=$(nmcli -t -f NAME,DEVICE connection show --active | awk -F: -v d="$iface" '$NF==d{sub(/:[^:]*$/,""); print; exit}')
    mkdir -p "$(dirname "$out")"

    mon=mon0

    restore() {
        set +e
        echo
        echo "Removing $mon and giving $iface back to NetworkManager…"
        iw dev "$mon" del 2>/dev/null
        ip link set "$iface" up
        nmcli device set "$iface" managed yes
        if [[ -n "$prev" ]]; then
            sleep 2
            nmcli --wait 30 connection up "$prev" ifname "$iface" >/dev/null && echo "Reconnected to $prev."
        fi
        [[ -f "$out" ]] && chown "$owner": "$out" "$(dirname "$out")"
        [[ -f "$out" ]] && echo "Capture saved to $out ($(stat -c %s "$out") bytes)."
    }
    trap restore EXIT

    # A separate monitor interface: switching $iface itself to monitor mode lets
    # wpa_supplicant re-attach and put it back in managed mode, and then nothing is
    # captured. $iface goes down so the radio stays on the camera's channel.
    echo "Adding $mon in monitor mode on channel $chan (previous connection: ${prev:-none})."
    nmcli device set "$iface" managed no
    ip link set "$iface" down
    iw dev "$iface" interface add "$mon" type monitor
    nmcli device set "$mon" managed no 2>/dev/null || true
    ip link set "$mon" up
    iw dev "$mon" set channel "$chan"

    echo "Checking that frames arrive (5 s)…"
    seen=$( { timeout -s INT 5 tcpdump -i "$mon" -c 50 -w /dev/null 2>&1 || true; } | awk '/packets captured/{print $1}')
    if [[ "${seen:-0}" -eq 0 ]]; then
        echo "No frames at all on channel $chan: this card can't capture here (or the camera's Wi-Fi is off)." >&2
        exit 1
    fi
    echo "OK: $seen frames in the first seconds."
    echo
    echo "Recording all 802.11 frames on channel $chan to $out."
    echo "Now do the session on the phone (e.g. Camera Remote -> Remote shooting)."
    echo "Press Ctrl-C here when it has finished."
    # Everything, beacons included: beacons without the camera's data frames would mean
    # the card can't see other stations' traffic.
    tcpdump -i "$mon" -U -w "$out" || true
    ;;
*)
    sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'
    exit 2
    ;;
esac
