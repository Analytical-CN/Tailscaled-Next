#!/system/bin/sh
# KernelSU module installer for Tailscaled Next (arm64-v8a only).
SKIPUNZIP=1
DEVKIT_PKG="com.analyticalcn.tailscalednext"

if [ "$BOOTMODE" != true ]; then
  abort "Install from KernelSU Manager, not recovery"
fi
case "$ARCH" in
  arm64) ;;
  *) abort "Tailscaled Next beta1004 supports arm64-v8a only" ;;
esac

# KernelSU hot-install protocol (YukiSU / SukiSU Ultra / compatible managers):
# the module has no system/ or boot-only payload, so let the manager swap the
# live directory and run hotinstall.sh right after installation.
HOT_INSTALL=false
if [ "$KSU_HAS_HOT_INSTALL" = "true" ]; then
  export MODULE_HOT_INSTALL_REQUEST=true
  export MODULE_HOT_RUN_SCRIPT=hotinstall.sh
  HOT_INSTALL=true
  ui_print "- Hot install requested (will restart the daemon without reboot)"
fi

ui_print "- Installing Tailscaled Next beta1004 for arm64"
unzip -oq "$ZIPFILE" -x 'META-INF/*' -d "$MODPATH" || abort "Module extraction failed"
[ -f "$MODPATH/manifest.sha256" ] || abort "Missing payload manifest"
CHECK="$MODPATH/.manifest.check"
grep -v 'META-INF/' "$MODPATH/manifest.sha256" > "$CHECK" 2>/dev/null || true
if [ ! -s "$CHECK" ] || ! ( cd "$MODPATH" && sha256sum -c "$CHECK" >/dev/null 2>&1 ); then
  rm -f "$CHECK"
  abort "Payload integrity verification failed"
fi
rm -f "$CHECK"

chmod 0755 "$MODPATH/bin/nextd" "$MODPATH/bin/tailscale" "$MODPATH/bin/tailscaled" 2>/dev/null
chmod 0755 "$MODPATH/control.sh" "$MODPATH/service.sh" "$MODPATH/action.sh" "$MODPATH/uninstall.sh" "$MODPATH/hotinstall.sh" 2>/dev/null
chmod 0644 "$MODPATH/module.prop" 2>/dev/null

# Stop and disable a legacy kernelsu-tailscaled runtime so only one identity owns the node key.
LEGACY=/data/adb/modules/kernelsu-tailscaled
if [ -d "$LEGACY" ]; then
  ui_print "- Stopping legacy kernelsu-tailscaled runtime"
  sh "$LEGACY/control.sh" stop >/dev/null 2>&1 || true
  touch "$LEGACY/disable" 2>/dev/null || true
fi
# Stop an older Tailscaled Next runtime before replacing files. With hot
# install the old daemon keeps serving until hotinstall.sh retires it after
# the manager swaps the live module directory.
if [ "$HOT_INSTALL" != true ] && [ -x /data/adb/modules/tailscaled-next/bin/nextd ]; then
  /data/adb/modules/tailscaled-next/bin/nextd shutdown >/dev/null 2>&1 || true
fi

# Install the optional-but-recommended silent auth helper APK.
if [ -f "$MODPATH/auth/tailscaled-next-auth.apk" ]; then
  ui_print "- Installing login helper"
  pm install -r "$MODPATH/auth/tailscaled-next-auth.apk" >/dev/null 2>&1 || true
  pm grant "$DEVKIT_PKG" android.permission.POST_NOTIFICATIONS >/dev/null 2>&1 || true
  for op in START_FOREGROUND RUN_IN_BACKGROUND RUN_ANY_IN_BACKGROUND SYSTEM_ALERT_WINDOW WAKE_LOCK; do
    appops set "$DEVKIT_PKG" "$op" allow >/dev/null 2>&1 || true
  done
  cmd deviceidle whitelist +"$DEVKIT_PKG" >/dev/null 2>&1 || true
fi

# Managers without the hot-install protocol stage into modules_update only;
# mirror to the live path for immediate use as before.
FINAL=/data/adb/modules/tailscaled-next
if [ "$HOT_INSTALL" != true ] && [ "$MODPATH" != "$FINAL" ] && [ -d /data/adb/modules ]; then
  mkdir -p "$FINAL" || abort "Cannot create module directory"
  cp -a "$MODPATH"/. "$FINAL"/ || abort "Cannot stage module files"
  chmod 0755 "$FINAL/bin/nextd" "$FINAL/bin/tailscale" "$FINAL/bin/tailscaled" 2>/dev/null
  chmod 0755 "$FINAL/control.sh" "$FINAL/service.sh" "$FINAL/action.sh" "$FINAL/uninstall.sh" "$FINAL/hotinstall.sh" 2>/dev/null
  chmod 0644 "$FINAL/module.prop" 2>/dev/null
  if [ ! -f "$FINAL/disable" ] && [ -x "$FINAL/bin/nextd" ]; then
    "$FINAL/bin/nextd" boot >/dev/null 2>&1 &
  fi
fi
ui_print "- Tailscaled Next installed; existing state is reused on first start"
