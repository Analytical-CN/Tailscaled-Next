#!/usr/bin/env bash
# @behavior: deploy
# @requires: commit
# @reads: none
# @writes: device
# @side-effect: yes
# @rollback: rollback-deploy
# @idempotent: no
# 推设备下载目录 + 热安装；机型闸门选择设备（USB>局域网>Tailscale）。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"
[ -f "$DEVICE_ENV" ] || die "缺少 $DEVICE_ENV" 20
# shellcheck disable=SC1090
. "$DEVICE_ENV"

[ -s "$ZIP_PATH" ] || die "产物不存在: $ZIP_PATH" 10
REMOTE_DIR="$REMOTE_DIR_BASE/$MODULE_ID"
mkdir -p "$FW_DIR"

adb_state() { "$ADB" devices 2>/dev/null | awk -v s="$1" '$1==s{print $2;exit}'; }
adb_model() { "$ADB" -s "$1" shell getprop ro.product.model 2>/dev/null | tr -d '\r\n'; }
adb_online() { "$ADB" devices 2>/dev/null | awk 'NR>1 && $2=="device"{print $1}'; }
rank() { case "$1" in 127.0.0.1:*|localhost:*) echo 4;; 100.*) echo 3;; *:*) echo 2;; *) echo 1;; esac; }
ensure_ts() {
  local ts=$1
  [ "$(adb_state "$ts")" = device ] && return 0
  "$ADB" disconnect "$ts" >/dev/null 2>&1 || true
  timeout 3 "$ADB" connect "$ts" >/dev/null 2>&1 || true
  [ "$(adb_state "$ts")" = device ]
}
pick() {
  local name=$1 model=$2 ts=$3 usb=$4
  if [ "$(adb_state "$usb")" = device ] && [ "$(adb_model "$usb")" = "$model" ]; then echo "$usb"; return 0; fi
  local best='' best_rank=99 sn r
  for sn in $(adb_online); do
    [ "$sn" = "$usb" ] && continue
    [ "$(adb_model "$sn")" = "$model" ] || continue
    r=$(rank "$sn"); if [ "$r" -lt "$best_rank" ]; then best=$sn; best_rank=$r; fi
  done
  if [ -n "$best" ] && [ "$best_rank" -lt 3 ]; then echo "$best"; return 0; fi
  local endpoint="$ts:${CF_ADB_TAILSCALE_PORT:-5354}"
  if ensure_ts "$endpoint" && [ "$(adb_model "$endpoint")" = "$model" ]; then echo "$endpoint"; return 0; fi
  [ -n "$best" ] && { echo "$best"; return 0; }
  return 1
}

TARGETS=""
: > "$FW_DIR/deployed-targets"
for entry in ${CF_INSTALL_TARGETS:-}; do
  local_name=${entry%%=*}; rest=${entry#*=}
  model=${rest%%|*}; rest=${rest#*|}
  ts=${rest%%|*}; usb=${rest#*|}
  serial=$(pick "$local_name" "$model" "$ts" "$usb") || die "$local_name 无在线且机型匹配设备" 30
  echo "deploy $local_name via $serial" >> "$FW_DIR/behavior.log"
  "$ADB" -s "$serial" shell "mkdir -p '$REMOTE_DIR'" >> "$FW_DIR/behavior.log" 2>&1 || die "$local_name 建目录失败" 30
  "$ADB" -s "$serial" push "$ZIP_PATH" "$REMOTE_DIR/" >> "$FW_DIR/behavior.log" 2>&1 || die "$local_name 推送失败" 30
  bash "$FRAMEWORK_PROJECT/lib/deploy-impl.sh" "$serial" "$MODULE_TREE" >> "$FW_DIR/behavior.log" 2>&1 || die "$local_name 热装失败" 40
  # deployed-targets 每行一条 "名字 serial"：verify/rollback-deploy 按行读取
  printf '%s %s\n' "$local_name" "$serial" >> "$FW_DIR/deployed-targets"
  TARGETS="$TARGETS $local_name=$serial"
done
[ -n "$TARGETS" ] || die "无可用设备" 30
emit "{\"targets\":\"${TARGETS# }\"}"
