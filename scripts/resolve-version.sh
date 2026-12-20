#!/usr/bin/env bash
# @behavior: resolve-version
# @reads: none
# @writes: none
# @side-effect: no
# @idempotent: yes
# 版本由 runner 计算并注入（§5.3），本行为只落 module.prop 并输出结果数据。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"

if [ "$FRAMEWORK_CHANNEL" = release ]; then
  log "release 链不写 module.prop，只提升 dev 验证产物"
else
  CODE=$(version_code "$FRAMEWORK_VERSION") || die "版本码计算失败" 10
  sed -i "s/^version=.*/version=$FRAMEWORK_VERSION/; s/^versionCode=.*/versionCode=$CODE/" "$FRAMEWORK_PROJECT/module.prop"
fi
emit "{\"version\":\"$FRAMEWORK_VERSION\",\"channel\":\"$FRAMEWORK_CHANNEL\"}"
