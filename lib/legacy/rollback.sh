#!/usr/bin/env bash
# Roll back to the legacy kernelsu-tailscaled module (keeps Next data intact).
set -euo pipefail
DEVKIT=${DEVKIT:-$HOME/Data/devkit}
ADB=${ADB:-$DEVKIT/bin/adb}
SERIAL=${SERIAL:-HA2A00BA}
"$ADB" -s "$SERIAL" shell "su -c '
if [ -x /data/adb/modules/tailscaled-next/bin/nextd ]; then
  /data/adb/modules/tailscaled-next/bin/nextd shutdown >/dev/null 2>&1 || true
fi
sleep 1.5
rm -f /data/adb/modules/kernelsu-tailscaled/disable
sh /data/adb/modules/kernelsu-tailscaled/control.sh start
'"
