#!/usr/bin/env bash
# 工程内热部署实现（规范 §4 lib/）：由 deploy 行为调用；工程差异全部来自 adapters/project.sh。
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
BASE=$(cd "$HERE/.." && pwd)
export FRAMEWORK_PROJECT="${FRAMEWORK_PROJECT:-$BASE}"
source "$BASE/adapters/project.sh"
DEVKIT=${DEVKIT:-$HOME/Data/devkit}
ADB=${ADB:-$DEVKIT/bin/adb}
SERIAL=$1
MOD=$2
[ -d "$MOD" ] || { echo "build/module missing" >&2; exit 1; }
HELPER="$HERE/deploy-device.sh"
[ -f "$HELPER" ] || { echo "deploy helper missing: $HELPER" >&2; exit 1; }
STAGE="/data/local/tmp/${MODULE_ID}-stage"
DHELPER="/data/local/tmp/${MODULE_ID}-deploy.sh"
DLOG="/data/local/tmp/${MODULE_ID}-deploy.log"

"$ADB" -s "$SERIAL" shell "rm -rf $STAGE"
"$ADB" -s "$SERIAL" push "$MOD" "$STAGE" >/dev/null
"$ADB" -s "$SERIAL" push "$HELPER" "$DHELPER" >/dev/null
"$ADB" -s "$SERIAL" shell "su -c 'rm -f $DLOG; chmod 0755 $DHELPER; setsid sh $DHELPER $STAGE $MODULE_ID $AUTH_PKG $AUTH_APK_NAME $LEGACY_MODULE_ID </dev/null >/dev/null 2>&1 & echo launched'" >/dev/null

# The old daemon runs USB-silent cleanup (restarts adbd) and stops Tailscale
# before the swap; detaching lets the device script finish even if this adb
# transport drops, then we wait for its deploy-ok marker.
i=0
out=""
while [ "$i" -lt 120 ]; do
  state=$("$ADB" devices 2>/dev/null | awk -v s="$SERIAL" '$1==s{print $2;exit}')
  if [ "$state" != "device" ]; then
    if [[ "$SERIAL" == *:* ]]; then
      "$ADB" connect "$SERIAL" >/dev/null 2>&1 || true
    else
      "$ADB" reconnect offline >/dev/null 2>&1 || true
    fi
  fi
  out=$("$ADB" -s "$SERIAL" shell "su -c 'cat $DLOG 2>/dev/null'" 2>/dev/null | tr -d '\r' || true)
  if printf '%s\n' "$out" | grep -q '^deploy-ok$'; then
    "$ADB" -s "$SERIAL" shell "su -c 'rm -f $DHELPER $DLOG'" >/dev/null 2>&1 || true
    echo deployed
    exit 0
  fi
  if printf '%s\n' "$out" | grep -q '^deploy-failed'; then
    printf '%s\n' "$out" >&2
    exit 1
  fi
  i=$((i + 1))
  sleep 0.5
done
printf 'deploy timeout after %ss; log:\n%s\n' "$((i / 2))" "$out" >&2
exit 1
