#!/system/bin/sh
# Stop owned processes; identity and configuration under /data/adb/tailscaled-next are preserved.
MODDIR=${0%/*}
if [ -x "$MODDIR/bin/nextd" ]; then
  "$MODDIR/bin/nextd" shutdown >/dev/null 2>&1
fi
