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
  # 提升 dev 验证产物：不重新编译，仅将已验证 dev 包里的 module.prop 改为正式
  # 版本并重建 manifest.sha256；其余成员逐字节保留。验证记录由框架通过
  # FRAMEWORK_VERIFIED 注入，不再依赖工程自建验证状态文件。
  [ -s "$MANIFEST" ] || die "缺少 dev 产物 manifest" 10
  [ -n "${FRAMEWORK_VERIFIED:-}" ] || die "缺少框架 dev 验证记录（FRAMEWORK_VERIFIED）" 10
  CODE=$(version_code "$FRAMEWORK_VERSION") || die "版本码计算失败" 10
  SHA=$(python3 "$FRAMEWORK_PROJECT/lib/promote-release.py" \
    "$FRAMEWORK_PROJECT" "$FRAMEWORK_VERSION" "$CODE" "$ZIP_PATH" "$FW_DIR/release-source.json" \
    "$MODULE_PROP_REL" "$ARCHIVE_MANIFEST" "$ARCHIVE_META_PREFIX") \
    || die "release 产物提升失败" 20
  [ -s "$ZIP_PATH" ] || die "提升产物不存在: $ZIP_PATH" 10
  REL=${ZIP_PATH#"$FRAMEWORK_PROJECT"/}
  emit "{\"artifacts\":{\"$REL\":\"$SHA\"},\"sha256\":\"$SHA\"}"
  exit 0
else
  # 旧构建脚本从 module.prop 读版本，此处 resolve-version 已写入，一致。
  bash "$FRAMEWORK_PROJECT/lib/build-impl.sh" || die "构建失败" 20
  [ -s "$ZIP_PATH" ] || die "构建产物不存在: $ZIP_PATH" 10
  SHA=$(sha256sum "$ZIP_PATH" | cut -d' ' -f1)
  REL=${ZIP_PATH#"$FRAMEWORK_PROJECT"/}
  emit "{\"artifacts\":{\"$REL\":\"$SHA\"},\"sha256\":\"$SHA\"}"
fi
