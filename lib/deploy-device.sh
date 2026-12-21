#!/system/bin/sh
# Device-side detach helper for `nextd` hot deploy. Started via setsid so the
# swap survives adbd/tailscaled restarts triggered by the old daemon's cleanup.
# Args: STAGE MODULE_ID AUTH_PKG AUTH_APK_NAME LEGACY_MODULE_ID
STAGE="$1"
MODULE_ID="$2"
AUTH_PKG="$3"
AUTH_APK_NAME="$4"
LEGACY_ID="$5"
LOG="/data/local/tmp/${MODULE_ID}-deploy.log"
OLD="/data/adb/modules/${MODULE_ID}"
LEGACY="/data/adb/modules/${LEGACY_ID}"
exec >> "$LOG" 2>&1
echo "begin"
finish() {
  rc=$?
  if [ "$rc" -eq 0 ]; then echo "deploy-ok"; else echo "deploy-failed:$rc"; fi
}
trap finish EXIT
set -e
if [ -x "$LEGACY/control.sh" ]; then
  sh "$LEGACY/control.sh" stop >/dev/null 2>&1 || true
  touch "$LEGACY/disable"
fi
if [ -x "$OLD/bin/nextd" ]; then "$OLD/bin/nextd" shutdown >/dev/null 2>&1 || true; fi
# Wait for the old daemon to release its flock; starting the new one while
# the old process still holds it makes `nextd boot` exit silently and leaves
# no daemon running until reboot.
i=0
while [ "$i" -lt 60 ] && pidof nextd >/dev/null 2>&1; do
  sleep 0.1
  i=$((i + 1))
done
if pidof nextd >/dev/null 2>&1; then
  kill -9 $(pidof nextd) >/dev/null 2>&1 || true
  sleep 0.2
fi
mkdir -p "$OLD"
rm -rf "$OLD"/*
cp -a "$STAGE"/. "$OLD"/
chmod 0755 "$OLD/bin/"* "$OLD"/*.sh
chmod 0644 "$OLD/module.prop"
chcon -R u:object_r:system_file:s0 "$OLD" || true
pm install -r "$OLD/auth/$AUTH_APK_NAME" >/dev/null 2>&1 || true
pm grant "$AUTH_PKG" android.permission.POST_NOTIFICATIONS >/dev/null 2>&1 || true
for op in START_FOREGROUND RUN_IN_BACKGROUND RUN_ANY_IN_BACKGROUND SYSTEM_ALERT_WINDOW WAKE_LOCK; do
  appops set "$AUTH_PKG" "$op" allow >/dev/null 2>&1 || true
done
cmd deviceidle whitelist +"$AUTH_PKG" >/dev/null 2>&1 || true
rm -rf "$STAGE"
setsid "$OLD/bin/nextd" boot </dev/null >/dev/null 2>&1 &
sleep 0.3
if ! pidof nextd >/dev/null 2>&1; then
  "$OLD/bin/nextd" boot </dev/null >/dev/null 2>&1 || true
fi
