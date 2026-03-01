#!/usr/bin/env bash
set -euo pipefail

# ----------------------------
# Config
# ----------------------------
PING_TARGET="1.1.1.1"
PING_COUNT=15
DOWNLOAD_URL="https://speed.hetzner.de/100MB.bin"

ts() { date +"%Y-%m-%d %H:%M:%S"; }

# ----------------------------
# Detect Wi-Fi device
# ----------------------------
WIFI_DEV=$(
  networksetup -listallhardwareports \
  | awk 'BEGIN{d=""} /Hardware Port: (Wi-Fi|AirPort)/{getline; if ($1=="Device:") {print $2; exit}}'
)

if [[ -z "${WIFI_DEV:-}" ]]; then
  echo "ERROR: Wi-Fi device not found"
  exit 1
fi

# ----------------------------
# Current Wi-Fi info
# ----------------------------
SSID=$(networksetup -getairportnetwork "$WIFI_DEV" 2>/dev/null | sed 's/^Current Wi-Fi Network: //')
IP=$(ipconfig getifaddr "$WIFI_DEV" 2>/dev/null || echo "-")

# ----------------------------
# Ping test
# ----------------------------
PING_OUT=$(ping -n -c "$PING_COUNT" "$PING_TARGET" 2>/dev/null || true)

LOSS=$(echo "$PING_OUT" | awk -F', ' '/packets transmitted/{print $3}' | awk '{print $1}' | tr -d '%')
AVG=$(echo "$PING_OUT" | awk -F'/' '/round-trip/{print $5}')

LOSS=${LOSS:-100}
AVG=${AVG:-nan}

# ----------------------------
# Download speed (Mbps)
# ----------------------------
BPS=$(curl -L -o /dev/null -s -w '%{speed_download}' "$DOWNLOAD_URL" || echo "0")
DL_Mbps=$(awk -v b="$BPS" 'BEGIN{printf "%.2f", (b*8)/1000000}')

# ----------------------------
# Output
# ----------------------------
cat <<EOF
Time: $(ts)
Wi-Fi Device: $WIFI_DEV
SSID: $SSID
IP: $IP

Ping Target: $PING_TARGET
Ping Avg RTT: ${AVG} ms
Packet Loss: ${LOSS} %

Download Speed: ${DL_Mbps} Mbps
EOF