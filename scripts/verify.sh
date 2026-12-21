#!/usr/bin/env bash
# @behavior: verify
# @requires: deploy
# @reads: none
# @writes: none
# @side-effect: no
# @idempotent: yes
# 独立行为（§8）：只读断言设备版本已切到新版本；成功后框架标记基线已验证。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"
[ -f "$DEVICE_ENV" ] || die "缺少 $DEVICE_ENV" 20
# shellcheck disable=SC1090
. "$DEVICE_ENV"

TARGETS_FILE="$FW_DIR/deployed-targets"
[ -f "$TARGETS_FILE" ] || die "无部署记录" 10
ADB=${ADB:-$DEVKIT/bin/adb}
FAILED=""
while read -r _name serial; do
  [ -n "$serial" ] || continue
  dev_ver=""
  for _i in 1 2 3 4 5 6 7 8 9 10 11 12; do
    state=$("$ADB" devices 2>/dev/null | awk -v s="$serial" '$1==s{print $2;exit}')
    if [ "$state" != "device" ]; then
      case "$serial" in *:*) "$ADB" connect "$serial" >/dev/null 2>&1 || true ;; esac
    fi
    dev_ver=$("$ADB" -s "$serial" shell "su -c 'grep ^version= /data/adb/modules/tailscaled-next/module.prop 2>/dev/null | cut -d= -f2'" 2>/dev/null | tr -d '\r' | tail -n1 || true)
    [ "$dev_ver" = "$FRAMEWORK_VERSION" ] && break
    [ "$_i" -lt 12 ] && sleep 1
  done
  [ "$dev_ver" = "$FRAMEWORK_VERSION" ] || FAILED="$FAILED $_name=$dev_ver"
done < "$TARGETS_FILE"
[ -z "$FAILED" ] || die "版本不一致:$FAILED" 40

# 基线标记：dev verify 成功后写已验证基线（§2），供 release 提升。
python3 - "$FW_DIR/verified-baseline.json" "$FRAMEWORK_PROJECT/adapters/version.py" "$FRAMEWORK_VERSION" "$FRAMEWORK_PROJECT" <<'PY' || die "基线标记失败" 20
import json, subprocess, sys
out, adapter, ver, proj = sys.argv[1:5]
r = json.loads(subprocess.run([sys.executable, adapter, "resolve", ver],
                              capture_output=True, text=True, check=True).stdout)
data = {"baseline": r["baseline"],
        "commit": subprocess.run(["git", "-C", proj, "rev-parse", "HEAD"],
                                 capture_output=True, text=True).stdout.strip()}
json.dump(data, open(out, "w", encoding="utf-8"), ensure_ascii=False)
PY
emit "{\"verified\":\"$FRAMEWORK_VERSION\"}"
