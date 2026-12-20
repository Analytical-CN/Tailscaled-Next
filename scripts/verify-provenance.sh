#!/usr/bin/env bash
# @behavior: verify-provenance
# @requires: verify-authorization
# @reads: none
# @writes: none
# @side-effect: no
# @idempotent: no
# 溯源：dev 链产物哈希必须与 dev 验证记录一致；release 链只允许在已验证 dev 包上
# 改写 module.prop 与 manifest.sha256（见 release-source.json），其余成员必须逐字节相同。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"

[ -s "$MANIFEST" ] || die "无 dev 产物 manifest" 10
[ -s "$FW_DIR/verified-baseline.json" ] || die "无 dev 验证记录，拒绝发布" 10
[ -s "$ZIP_PATH" ] || die "产物不存在" 10

if [ "$FRAMEWORK_CHANNEL" = release ]; then
  [ -s "$FW_DIR/release-source.json" ] || die "缺少 release 溯源记录" 10
  CODE=$(version_code "$FRAMEWORK_VERSION") || die "版本码计算失败" 10
  python3 - "$FRAMEWORK_PROJECT" "$MANIFEST" "$FW_DIR/verified-baseline.json" "$FW_DIR/release-source.json" "$ZIP_PATH" "$FRAMEWORK_VERSION" "$CODE" <<'PY' || die "release 溯源校验失败" 40
import hashlib, json, os, sys, zipfile
proj, man_p, base_p, prov_p, zip_p, ver, code = sys.argv[1:8]
man = json.load(open(man_p, encoding="utf-8"))
base = json.load(open(base_p, encoding="utf-8"))
prov = json.load(open(prov_p, encoding="utf-8"))
def digest(data):
    return hashlib.sha256(data).hexdigest()
def file_digest(path):
    return digest(open(path, "rb").read())
def fail(msg):
    sys.stderr.write(msg + "\n")
    sys.exit(1)

src_zip = os.path.join(proj, "build", man.get("zip", ""))
if man.get("channel") != "dev":
    fail("manifest 非 dev 链产物")
if not base.get("commit") or base.get("commit") != prov.get("verifiedCommit"):
    fail("verification baseline 与溯源记录不一致")
if not os.path.isfile(src_zip) or file_digest(src_zip) != man.get("sha256"):
    fail("dev 源产物缺失或哈希不符")
if prov.get("sourceSha256") != man.get("sha256") or prov.get("sourceZip") != man.get("zip"):
    fail("溯源记录与 dev manifest 不符")
if prov.get("releaseVersion") != ver or int(prov.get("releaseCode", -1)) != int(code):
    fail("release 版本或版本码与溯源记录不符")
if prov.get("releaseZip") != os.path.basename(zip_p) or prov.get("releaseSha256") != file_digest(zip_p):
    fail("release 产物哈希与溯源记录不符")

with zipfile.ZipFile(src_zip) as zs, zipfile.ZipFile(zip_p) as zr:
    sf = {i.filename: zs.read(i.filename) for i in zs.infolist() if not i.is_dir()}
    rf = {i.filename: zr.read(i.filename) for i in zr.infolist() if not i.is_dir()}
    if set(sf) != set(rf):
        fail("release 包成员集合与 dev 包不同")
    for name, blob in sf.items():
        if name in ("module.prop", "manifest.sha256"):
            continue
        if rf[name] != blob:
            fail("release 包改动了非白名单成员: " + name)
    mp_lines = rf["module.prop"].decode("utf-8").splitlines()
    if ("version=" + ver) not in mp_lines or ("versionCode=" + str(int(code))) not in mp_lines:
        fail("release module.prop 版本不符")
    covered = {}
    for line in rf["manifest.sha256"].decode("utf-8").splitlines():
        if not line.strip():
            continue
        h, n = line.split("  ", 1)
        if n == "manifest.sha256" or n.startswith("META-INF/"):
            fail("manifest 包含非法路径: " + n)
        covered[n] = h
    expected = sorted(n for n in rf if n != "manifest.sha256" and not n.startswith("META-INF/"))
    if sorted(covered) != expected:
        fail("manifest 覆盖文件集合不符")
    for name, h in covered.items():
        if digest(rf[name]) != h:
            fail("manifest 哈希不符: " + name)
PY
else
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
fi
emit '{"provenance":"ok"}'
