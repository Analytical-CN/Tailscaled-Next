#!/usr/bin/env bash
# @behavior: rollback-deploy
# @reads: none
# @writes: device
# @side-effect: yes
# @rollback: rollback-deploy
# @idempotent: yes
# 回滚 deploy：停守护、恢复备份的旧模块（若存在）。无备份则仅停守护。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"
[ -f "$DEVICE_ENV" ] || die "缺少 $DEVICE_ENV" 20
# shellcheck disable=SC1090
. "$DEVICE_ENV"

TARGETS_FILE="$FW_DIR/deployed-targets"
[ -f "$TARGETS_FILE" ] || { log "无部署记录，跳过"; emit '{"rollback":"rollback-deploy"}'; exit 0; }
ADB=${ADB:-$DEVKIT/bin/adb}
while read -r _name serial; do
  [ -n "$serial" ] || continue
  "$ADB" -s "$serial" shell "su -c '
OLD=/data/adb/modules/tailscaled-next
[ -x \"\$OLD/bin/nextd\" ] && \"\$OLD/bin/nextd\" shutdown >/dev/null 2>&1 || true
B=\$(ls -d /data/local/tmp/tsnext-backup-r* 2>/dev/null | tail -1)
if [ -n \"\$B\" ] && [ -d \"\$B/module\" ]; then
  rm -rf \"\$OLD\"/*; cp -a \"\$B/module/.\" \"\$OLD\"/ 2>/dev/null || true
  \"\$OLD/bin/nextd\" boot >/dev/null 2>&1 || true
  echo restored
else
  echo stopped
fi
'" >> "$FW_DIR/behavior.log" 2>&1 || log "回滚 $serial 失败（详见 behavior.log）"
done < "$TARGETS_FILE"
rm -f "$TARGETS_FILE"
emit '{"rollback":"rollback-deploy"}'
