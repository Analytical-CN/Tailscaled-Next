#!/usr/bin/env bash
# @behavior: verify-provenance
# @requires: verify-authorization
# @reads: none
# @writes: none
# @side-effect: no
# @idempotent: no
# 溯源：release 链校验源 dev 包/验证记录（框架 FRAMEWORK_VERIFIED 注入）与提升包
# 白名单成员逐字节一致；dev 链仅校验本次产物 manifest 与磁盘包哈希一致。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"

[ -s "$MANIFEST" ] || die "无 dev 产物 manifest" 10
[ -s "$ZIP_PATH" ] || die "产物不存在" 10
SHA=$(sha256sum "$ZIP_PATH" | cut -d' ' -f1)

if [ "$FRAMEWORK_CHANNEL" = release ]; then
  [ -n "${FRAMEWORK_VERIFIED:-}" ] || die "无 dev 验证记录，拒绝发布" 10
  [ -s "$FW_DIR/release-source.json" ] || die "缺少 release 溯源记录" 10
  CODE=$(version_code "$FRAMEWORK_VERSION") || die "版本码计算失败" 10
  BASE=$(python3 "$FRAMEWORK_PROJECT/adapters/version.py" resolve "$FRAMEWORK_VERSION" \
    | python3 -c 'import json,sys;print(json.load(sys.stdin)["baseline"])')
  python3 - "$FRAMEWORK_PROJECT" "$MANIFEST" "$FW_DIR/release-source.json" "$ZIP_PATH" "$SHA" \
    "$FRAMEWORK_VERSION" "$CODE" "$BASE" "$MODULE_PROP_REL" "$ARCHIVE_MANIFEST" \
    "$RELEASE_WHITELIST" "$ARCHIVE_META_PREFIX" <<'PY' || die "release 溯源校验失败" 40
import hashlib, json, os, sys, zipfile
(proj, man_p, prov_p, zip_p, zip_sha, ver, code, base, mp_name,
 man_name, whitelist, meta_prefix) = sys.argv[1:13]
man = json.load(open(man_p, encoding="utf-8"))
prov = json.load(open(prov_p, encoding="utf-8"))
try:
    verified = json.loads(os.environ.get("FRAMEWORK_VERIFIED", "") or "{}")
except json.JSONDecodeError:
    sys.stderr.write("FRAMEWORK_VERIFIED 非法 JSON\n"); sys.exit(1)
allowed = set(whitelist.split())
def digest(data):
    return hashlib.sha256(data).hexdigest()
def file_digest(path):
    return digest(open(path, "rb").read())
def fail(msg):
    sys.stderr.write(msg + "\n"); sys.exit(1)

src_zip = os.path.join(proj, "build", man.get("zip", ""))
if man.get("channel") != "dev":
    fail("manifest 非 dev 链产物")
if man.get("version") != verified.get("version") or man.get("version") != prov.get("sourceVersion"):
    fail("验证记录与 dev manifest 版本不符")
if verified.get("baseline") != base or prov.get("verifiedBaseline") != base:
    fail("验证记录基线不符")
if not verified.get("commit") or verified.get("commit") != prov.get("verifiedCommit"):
    fail("verification baseline 与溯源记录不一致")
if not os.path.isfile(src_zip) or file_digest(src_zip) != man.get("sha256"):
    fail("dev 源产物缺失或哈希不符")
arts = verified.get("artifacts") or {}
if not any(k.endswith(man.get("zip", "")) and v == man.get("sha256") for k, v in arts.items()):
    fail("框架验证记录缺少 dev 包产物哈希")
if prov.get("sourceSha256") != man.get("sha256") or prov.get("sourceZip") != man.get("zip"):
    fail("溯源记录与 dev manifest 不符")
if prov.get("releaseVersion") != ver or int(prov.get("releaseCode", -1)) != int(code):
    fail("release 版本或版本码与溯源记录不符")
if prov.get("releaseZip") != os.path.basename(zip_p) or prov.get("releaseSha256") != zip_sha:
    fail("release 产物哈希与溯源记录不符")

with zipfile.ZipFile(src_zip) as zs, zipfile.ZipFile(zip_p) as zr:
    sf = {i.filename: zs.read(i.filename) for i in zs.infolist() if not i.is_dir()}
    rf = {i.filename: zr.read(i.filename) for i in zr.infolist() if not i.is_dir()}
    if set(sf) != set(rf):
        fail("release 包成员集合与 dev 包不同")
    for name, blob in sf.items():
        if name in allowed:
            continue
        if rf[name] != blob:
            fail("release 包改动了非白名单成员: " + name)
    mp_lines = rf[mp_name].decode("utf-8").splitlines()
    if ("version=" + ver) not in mp_lines or ("versionCode=" + str(int(code))) not in mp_lines:
        fail("release module.prop 版本不符")
    covered = {}
    for line in rf[man_name].decode("utf-8").splitlines():
        if not line.strip():
            continue
        h, n = line.split("  ", 1)
        if n == man_name or n.startswith(meta_prefix):
            fail("manifest 包含非法路径: " + n)
        covered[n] = h
    expected = sorted(n for n in rf if n != man_name and not n.startswith(meta_prefix))
    if sorted(covered) != expected:
        fail("manifest 覆盖文件集合不符")
    for name, h in covered.items():
        if digest(rf[name]) != h:
            fail("manifest 哈希不符: " + name)
PY
else
  python3 - "$MANIFEST" "$SHA" "$FRAMEWORK_VERSION" <<'PY' || die "溯源哈希不符" 40
import json, sys
man = json.load(open(sys.argv[1], encoding="utf-8"))
sha, want = sys.argv[2], sys.argv[3]
if man.get("sha256") != sha:
    sys.stderr.write("产物哈希与 manifest 不符\n"); sys.exit(1)
if man.get("channel") != "dev":
    sys.stderr.write("manifest 非 dev 链产物\n"); sys.exit(1)
if man.get("version") != want:
    sys.stderr.write("manifest 版本与本次构建不符\n"); sys.exit(1)
PY
fi
emit '{"provenance":"ok"}'
