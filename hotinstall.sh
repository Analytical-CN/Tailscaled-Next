#!/system/bin/sh
# KernelSU hot-install hook (YukiSU / SukiSU Ultra protocol).
# Runs from the newly promoted module directory right after the manager swaps
# the live tree. Retire the old nextd daemon, then boot the new one.
case "$0" in
  */*) MODDIR="${0%/*}" ;;
  *) MODDIR="$(pwd)" ;;
esac
MODDIR="$(cd "$MODDIR" 2>/dev/null && pwd)"
[ -n "$MODDIR" ] || MODDIR=/data/adb/modules/tailscaled-next
NEXTD="$MODDIR/bin/nextd"
DATA=/data/adb/tailscaled-next

[ -x "$NEXTD" ] || exit 0

"$NEXTD" shutdown >/dev/null 2>&1 || true
i=0
while [ "$i" -lt 80 ]; do
  [ -S "$DATA/run/nextd.sock" ] || break
  sleep 0.1
  i=$((i + 1))
done
if [ -f "$DATA/run/nextd.pid" ]; then
  P=$(cat "$DATA/run/nextd.pid" 2>/dev/null)
  if [ -n "$P" ] && [ -d "/proc/$P" ]; then
    kill -9 "$P" 2>/dev/null || true
  fi
fi
sleep 0.3
"$NEXTD" boot >/dev/null 2>&1 &
exit 0
