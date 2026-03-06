#!/usr/bin/env bash
set -euo pipefail

BENCHMARK=false

if [[ "${1:-}" == "--benchmark" ]]; then
  BENCHMARK=true
fi

WIFI_DEV=$(
  system_profiler SPAirPortDataType 2>/dev/null |
    awk '/^[[:space:]]+en[0-9]+:$/ { sub(":", "", $1); print $1; exit }'
)

if [[ -z "${WIFI_DEV:-}" ]]; then
  echo "ERROR: Wi-Fi device not found"
  exit 1
fi

KNOWN_NETWORKS=$(
  networksetup -listpreferredwirelessnetworks "$WIFI_DEV" |
    tail -n +2 |
    sed 's/^[[:space:]]*//' |
    sed '/^$/d'
)

if [[ -z "${KNOWN_NETWORKS:-}" ]]; then
  echo "ERROR: No known Wi-Fi networks found"
  exit 1
fi

SWIFT_SCAN=$(mktemp -t wifi-scan)
trap 'rm -f "$SWIFT_SCAN"' EXIT

cat >"$SWIFT_SCAN" <<'EOF'
import Foundation
import CoreWLAN

let wifiClient = CWWiFiClient.shared()
guard let interface = wifiClient.interface() else {
    print("ERROR: No Wi-Fi interface found")
    exit(1)
}

do {
    let networks = try interface.scanForNetworks(withSSID: nil)
    var seen = Set<String>()

    for network in networks.sorted(by: { $0.rssiValue > $1.rssiValue }) {
        let ssid = (network.ssid ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        if ssid.isEmpty || seen.contains(ssid) {
            continue
        }
        seen.insert(ssid)
        print("\(ssid)\t\(network.rssiValue)")
    }

    if seen.isEmpty {
        print("ERROR: No available Wi-Fi networks found")
        exit(1)
    }
} catch {
    print("ERROR: Scan failed - \(error)")
    exit(1)
}
EOF

set +e
SCAN_RESULT=$(swift "$SWIFT_SCAN" 2>&1)
SCAN_STATUS=$?
set -e

if [[ $SCAN_STATUS -ne 0 ]]; then
  echo "$SCAN_RESULT"
  exit "$SCAN_STATUS"
fi

AVAILABLE_KNOWN=$(
  awk -F '\t' 'NR==FNR { known[$0]=1; next } known[$1]' \
    <(printf '%s\n' "$KNOWN_NETWORKS") \
    <(printf '%s\n' "$SCAN_RESULT")
)

if [[ -z "${AVAILABLE_KNOWN:-}" ]]; then
  echo "ERROR: No available known Wi-Fi networks found"
  exit 1
fi

if ! $BENCHMARK; then
  printf '%s\n' "$AVAILABLE_KNOWN" | cut -f1
  exit 0
fi

CURRENT_SSID=$(networksetup -getairportnetwork "$WIFI_DEV" 2>/dev/null | sed 's/^Current Wi-Fi Network: //')
PING_TARGET="1.1.1.1"
PING_COUNT=5
DOWNLOAD_URL="https://speed.hetzner.de/10MB.bin"
CONNECT_WAIT=5

restore_current_wifi() {
  if [[ -n "${CURRENT_SSID:-}" ]]; then
    networksetup -setairportnetwork "$WIFI_DEV" "$CURRENT_SSID" >/dev/null 2>&1 || true
  fi
}

trap 'rm -f "$SWIFT_SCAN"; restore_current_wifi' EXIT

printf '%-32s %-6s %-10s %-8s\n' "SSID" "RSSI" "Ping(ms)" "Down(Mb)"
printf '%-32s %-6s %-10s %-8s\n' "--------------------------------" "------" "----------" "--------"

while IFS=$'\t' read -r ssid rssi; do
  networksetup -setairportnetwork "$WIFI_DEV" "$ssid" >/dev/null
  sleep "$CONNECT_WAIT"

  PING_OUT=$(ping -n -c "$PING_COUNT" "$PING_TARGET" 2>/dev/null || true)
  AVG=$(printf '%s\n' "$PING_OUT" | awk -F'/' '/round-trip/{print $5}')
  AVG=${AVG:-nan}

  BPS=$(curl -L -o /dev/null -s -w '%{speed_download}' "$DOWNLOAD_URL" || echo "0")
  DL_Mbps=$(awk -v b="$BPS" 'BEGIN{printf "%.2f", (b*8)/1000000}')

  printf '%-32s %-6s %-10s %-8s\n' "$ssid" "$rssi" "$AVG" "$DL_Mbps"
done < <(printf '%s\n' "$AVAILABLE_KNOWN")
