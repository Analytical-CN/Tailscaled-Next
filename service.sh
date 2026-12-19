#!/system/bin/sh
# Tailscaled Next boot hook. Launches the Rust daemon detached; the daemon owns
# every managed process and re-checks the module enable switch itself.
MODDIR=${0%/*}
[ -f "$MODDIR/disable" ] && exit 0
while [ "$(getprop sys.boot_completed)" != "1" ]; do
  sleep 1
done
sleep 2
[ -f "$MODDIR/disable" ] && exit 0
[ -x "$MODDIR/bin/nextd" ] || exit 0
"$MODDIR/bin/nextd" boot >/dev/null 2>&1 &
exit 0
