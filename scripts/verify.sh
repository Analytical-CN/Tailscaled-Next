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
    dev_ver=$("$ADB" -s "$serial" shell "su -c 'grep ^version= $MODULE_DIR/$MODULE_PROP_REL 2>/dev/null | cut -d= -f2'" 2>/dev/null | tr -d '\r' | tail -n1 || true)
    [ "$dev_ver" = "$FRAMEWORK_VERSION" ] && break
    [ "$_i" -lt 12 ] && sleep 1
  done
  [ "$dev_ver" = "$FRAMEWORK_VERSION" ] || FAILED="$FAILED $_name=$dev_ver"
done < "$TARGETS_FILE"
[ -z "$FAILED" ] || die "版本不一致:$FAILED" 40
# 验证记录、commit 与产物清单由框架在链条成功后统一落盘（§2），此处不再自建状态。
emit "{\"verified\":\"$FRAMEWORK_VERSION\"}"
