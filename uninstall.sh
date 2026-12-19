#!/system/bin/sh
# Stop owned processes; identity and configuration under /data/adb/tailscaled-next are preserved.
MODDIR=${0%/*}
if [ -x "$MODDIR/bin/nextd" ]; then
  "$MODDIR/bin/nextd" shutdown >/dev/null 2>&1
fi
# Remove the helper's battery exemption; identity/config under /data/adb/tailscaled-next is kept.
cmd deviceidle whitelist -com.analyticalcn.tailscalednext >/dev/null 2>&1 || true
