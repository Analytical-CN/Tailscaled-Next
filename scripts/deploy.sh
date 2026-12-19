#!/usr/bin/env bash
# Hot-deploy the built module to a rooted device (default Y700 USB serial).
set -euo pipefail
BASE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
DEVKIT=${DEVKIT:-$HOME/Data/devkit}
ADB=${ADB:-$DEVKIT/bin/adb}
SERIAL=${SERIAL:-HA2A00BA}
MOD="$BASE/build/module"
[ -d "$MOD" ] || { echo "build/module missing; run scripts/build.sh first" >&2; exit 1; }
STAGE=/data/local/tmp/tsnext-stage

"$ADB" -s "$SERIAL" shell "rm -rf $STAGE"
"$ADB" -s "$SERIAL" push "$MOD" "$STAGE" >/dev/null
"$ADB" -s "$SERIAL" shell "su -c '
set -e
OLD=/data/adb/modules/tailscaled-next
LEGACY=/data/adb/modules/kernelsu-tailscaled
if [ -x \"\$LEGACY/control.sh\" ]; then
  sh \"\$LEGACY/control.sh\" stop >/dev/null 2>&1 || true
  touch \"\$LEGACY/disable\"
fi
if [ -x \"\$OLD/bin/nextd\" ]; then \"\$OLD/bin/nextd\" shutdown >/dev/null 2>&1 || true; fi
sleep 1.5
mkdir -p \"\$OLD\"
rm -rf \"\$OLD\"/*
cp -a $STAGE/. \"\$OLD\"/
chmod 0755 \"\$OLD/bin/\"* \"\$OLD\"/*.sh
chmod 0644 \"\$OLD/module.prop\"
chcon -R u:object_r:system_file:s0 \"\$OLD\" || true
pm install -r \"\$OLD/auth/tailscaled-next-auth.apk\" >/dev/null 2>&1 || true
pm grant com.analyticalcn.tailscalednext android.permission.POST_NOTIFICATIONS >/dev/null 2>&1 || true
for op in START_FOREGROUND RUN_IN_BACKGROUND RUN_ANY_IN_BACKGROUND SYSTEM_ALERT_WINDOW WAKE_LOCK; do
  appops set com.analyticalcn.tailscalednext \"\$op\" allow >/dev/null 2>&1 || true
done
cmd deviceidle whitelist +com.analyticalcn.tailscalednext >/dev/null 2>&1 || true
rm -rf $STAGE
\"\$OLD/bin/nextd\" boot >/dev/null 2>&1 || true
echo deployed
'"
