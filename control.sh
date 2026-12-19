#!/system/bin/sh
# Thin compatibility wrapper. All logic lives in the Rust nextd binary.
MODDIR=$(cd "${0%/*}" 2>/dev/null && pwd -P) || MODDIR=/data/adb/modules/tailscaled-next
[ -x "$MODDIR/bin/nextd" ] || MODDIR=/data/adb/modules/tailscaled-next
exec "$MODDIR/bin/nextd" "$@"
