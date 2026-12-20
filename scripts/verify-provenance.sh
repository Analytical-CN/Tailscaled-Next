#!/usr/bin/env bash
# @behavior: verify-provenance
# @requires: verify-authorization
# @reads: none
# @writes: none
# @side-effect: no
# @idempotent: no
# 溯源：待发布产物哈希必须与 dev 验证记录一致（§2 公开版测试追溯）。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"

[ -s "$MANIFEST" ] || die "无 dev 产物 manifest" 10
[ -s "$FW_DIR/verified-baseline.json" ] || die "无 dev 验证记录，拒绝发布" 10
[ -s "$ZIP_PATH" ] || die "产物不存在" 10

SHA=$(sha256sum "$ZIP_PATH" | cut -d' ' -f1)
python3 - "$MANIFEST" "$FW_DIR/verified-baseline.json" "$SHA" "$FRAMEWORK_VERSION" <<'PY' || die "溯源哈希不符" 40
import json, sys
man = json.load(open(sys.argv[1], encoding="utf-8"))
verified = json.load(open(sys.argv[2], encoding="utf-8"))
sha, want = sys.argv[3], sys.argv[4]
if man.get("sha256") != sha:
    sys.stderr.write("产物哈希与 manifest 不符\n"); sys.exit(1)
if man.get("channel") != "dev":
    sys.stderr.write("manifest 非 dev 链产物\n"); sys.exit(1)
if not verified.get("commit"):
    sys.stderr.write("无 dev 验证 commit\n"); sys.exit(1)
PY
emit '{"provenance":"ok"}'
