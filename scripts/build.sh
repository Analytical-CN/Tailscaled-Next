#!/usr/bin/env bash
# @behavior: build
# @requires: fingerprint
# @reads: none
# @writes: artifacts
# @side-effect: no
# @idempotent: yes
# 纯构建（放宽档）：release 链复用 dev 验证产物，不重新构建（§2）。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"

if [ "$FRAMEWORK_CHANNEL" = release ]; then
  [ -s "$ZIP_PATH" ] || die "缺少 dev 验证产物: $ZIP_PATH" 10
  log "release 复用产物: $ZIP_NAME"
else
  # 旧构建脚本从 module.prop 读版本，此处 resolve-version 已写入，一致。
  bash "$FRAMEWORK_PROJECT/lib/build-impl.sh" || die "构建失败" 20
  [ -s "$ZIP_PATH" ] || die "构建产物不存在: $ZIP_PATH" 10
fi
emit "{\"artifacts\":\"$ZIP_PATH\"}"
