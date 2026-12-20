#!/usr/bin/env bash
# 本地发版闭环：升版本号 → 打包 → 推送设备下载目录 → 热安装。
# 不碰 GitHub。正常只输出一行；失败一次性吐出全部缓冲日志。
set -euo pipefail

BASE=$(cd "$(dirname "$0")/.." && pwd)
DEVKIT=${DEVKIT:-$HOME/Data/devkit}
ADB_SH=${ADB_SH:-$DEVKIT/adb/adb.sh}
mkdir -p "$BASE/temp"
LOG_FILE="$BASE/temp/release.log.$$"
: > "$LOG_FILE"

on_exit() {
  rc=$?
  trap - EXIT
  if [ "$rc" -ne 0 ]; then
    printf 'release failed rc=%s\n' "$rc"
    if [ -s "$LOG_FILE" ]; then cat "$LOG_FILE"; fi
  fi
  rm -f "$LOG_FILE"
  exit "$rc"
}
trap on_exit EXIT

log()  { printf '%s\n' "$*" >> "$LOG_FILE"; }
fail() { log "ERROR: $*"; exit 1; }
run()  { log "+ $*"; "$@" >> "$LOG_FILE" 2>&1; }

[ -f "$DEVKIT/env/device.env" ] || fail "缺少 $DEVKIT/env/device.env"
DEVKIT="$DEVKIT" . "$DEVKIT/env/device.env"
ADB=${ADB:-$ADB_BIN}
[ -x "$ADB" ] || fail "adb 不可用: $ADB"
[ -n "${CF_INSTALL_TARGETS:-}" ] || fail "CF_INSTALL_TARGETS 为空"
TAILSCALE_PORT=${CF_ADB_TAILSCALE_PORT:-5354}

# ---- 版本号：默认递增，允许 VERSION / VERSION_CODE 覆盖 ----
PROP="$BASE/module.prop"
CUR_VER=$(sed -n 's/^version=//p' "$PROP" | head -n1)
CUR_CODE=$(sed -n 's/^versionCode=//p' "$PROP" | head -n1)
case "$CUR_CODE" in ''|*[!0-9]*) fail "module.prop versionCode 非法: $CUR_CODE" ;; esac
case "$CUR_VER" in ''|*[!A-Za-z0-9._-]*) fail "module.prop version 非法: $CUR_VER" ;; esac
if [ -n "${VERSION:-}" ]; then
  NEW_VER=$VERSION
  NEW_CODE=${VERSION_CODE:-$(printf '%s' "$NEW_VER" | sed -n 's/^beta\([0-9][0-9]*\)$/\1/p')}
elif git -C "$BASE" rev-parse -q --verify "refs/tags/$CUR_VER" >/dev/null 2>&1; then
  # 当前版本已发过才递增；未发版版本直接复用，避免跳过 beta1004 这类手工预升版本。
  NEW_CODE=$((CUR_CODE + 1))
  NEW_VER="beta$NEW_CODE"
else
  NEW_VER=$CUR_VER
  NEW_CODE=$CUR_CODE
fi
case "$NEW_CODE" in ''|*[!0-9]*) fail "versionCode 非法: $NEW_CODE" ;; esac
sed -i "s/^version=.*/version=$NEW_VER/; s/^versionCode=.*/versionCode=$NEW_CODE/" "$PROP"
log "version=$NEW_VER code=$NEW_CODE"

MODULE_NAME=$(sed -n 's/^name=//p' "$PROP" | head -n1)
MODULE_DIR_NAME=${MODULE_DIR_NAME:-$MODULE_NAME}
[ -n "$MODULE_DIR_NAME" ] || fail "module.prop name 为空"
REMOTE_DIR="/sdcard/Download/Magisk/$MODULE_DIR_NAME"

# ---- 设备选择与机型闸门（USB > 局域网 > Tailscale） ----
adb_state() {
  "$ADB" devices 2>/dev/null | awk -v s="$1" '$1 == s { print $2; exit }'
}
adb_model() {
  "$ADB" -s "$1" shell getprop ro.product.model 2>/dev/null | tr -d '\r\n'
}
adb_online() {
  "$ADB" devices 2>/dev/null | awk 'NR > 1 && $2 == "device" { print $1 }'
}
transport_rank() {
  case "$1" in
    127.0.0.1:*|localhost:*) printf '4\n' ;;
    100.*) printf '3\n' ;;
    *:*) printf '2\n' ;;
    *) printf '1\n' ;;
  esac
}
ensure_tailscale() {
  ts=$1
  [ "$(adb_state "$ts")" = device ] && return 0
  "$ADB" disconnect "$ts" >/dev/null 2>&1 || true
  if command -v timeout >/dev/null 2>&1; then
    timeout 3 "$ADB" connect "$ts" >/dev/null 2>&1 || true
  else
    "$ADB" connect "$ts" >/dev/null 2>&1 || true
  fi
  [ "$(adb_state "$ts")" = device ]
}
pick_transport() {
  _name=$1 _model=$2 _ts_ip=$3 _usb=$4
  if [ "$(adb_state "$_usb")" = device ] && [ "$(adb_model "$_usb")" = "$_model" ]; then
    printf '%s' "$_usb"
    return 0
  fi
  best='' best_rank=99
  for sn in $(adb_online); do
    [ "$sn" = "$_usb" ] && continue
    [ "$(adb_model "$sn")" = "$_model" ] || continue
    rank=$(transport_rank "$sn")
    if [ "$rank" -lt "$best_rank" ]; then best=$sn; best_rank=$rank; fi
  done
  if [ -n "$best" ] && [ "$best_rank" -lt 3 ]; then
    printf '%s' "$best"
    return 0
  fi
  ts="$_ts_ip:$TAILSCALE_PORT"
  if ensure_tailscale "$ts" && [ "$(adb_model "$ts")" = "$_model" ]; then
    printf '%s' "$ts"
    return 0
  fi
  if [ -n "$best" ]; then printf '%s' "$best"; return 0; fi
  return 1
}

# ---- 发版链 ----
run bash "$BASE/scripts/build.sh"
ZIP="$BASE/build/Tailscaled-Next-$NEW_VER.zip"
[ -f "$ZIP" ] || fail "构建产物不存在: $ZIP"

count=0
for entry in $CF_INSTALL_TARGETS; do
  t_name=${entry%%=*}
  rest=${entry#*=}
  t_model=${rest%%|*}; rest=${rest#*|}
  t_ts=${rest%%|*}; t_usb=${rest#*|}
  serial=$(pick_transport "$t_name" "$t_model" "$t_ts" "$t_usb") || fail "$t_name 无在线且机型匹配的设备"
  log "$t_name -> $serial"
  run "$ADB" -s "$serial" shell "mkdir -p \"$REMOTE_DIR\""
  run "$ADB" -s "$serial" push "$ZIP" "$REMOTE_DIR/"
  run env SERIAL="$serial" ADB="$ADB" bash "$BASE/scripts/deploy.sh"
  count=$((count + 1))
done

printf 'release ok version=%s zip=%s targets=%s\n' "$NEW_VER" "$(basename "$ZIP")" "$count"
