#!/usr/bin/env bash
# @behavior: verify-authorization
# @requires: resolve-version
# @reads: none
# @writes: none
# @side-effect: no
# @idempotent: yes
# 静默校验发布授权：CHANGELOG 当前版本节存在（§0 授权来自预配置，不现场询问）。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"

[ -s "$FRAMEWORK_PROJECT/CHANGELOG.md" ] || die "CHANGELOG 缺失" 10
BASE=$(python3 "$FRAMEWORK_PROJECT/adapters/version.py" resolve "$FRAMEWORK_VERSION" | python3 -c 'import json,sys;print(json.load(sys.stdin)["baseline"])')
grep -q "$BASE" "$FRAMEWORK_PROJECT/CHANGELOG.md" || die "CHANGELOG 缺 $BASE 版本节" 10
emit '{"authorization":"ok"}'
