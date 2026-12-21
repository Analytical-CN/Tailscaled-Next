#!/usr/bin/env python3
"""Promote the verified dev module package to a release package.

The release chain must not recompile: it takes the exact ZIP that the dev
chain verified (validation data comes from the framework-injected
FRAMEWORK_VERIFIED env, not a project-side state file) and only rewrites
`module.prop` (release version/versionCode) plus the internal
`manifest.sha256` that covers it. Every other archive member is copied
byte-for-byte with its original metadata. A small JSON record is written for
verify-provenance.
"""
import hashlib
import json
import os
import sys
import zipfile

proj, version, code, out_zip, prov_path, mp_name, man_name, meta_prefix = sys.argv[1:9]
code = int(code)
fw = os.path.join(proj, ".framework")
with open(os.path.join(fw, "manifest.json"), encoding="utf-8") as f:
    dev_manifest = json.load(f)
try:
    verified = json.loads(os.environ.get("FRAMEWORK_VERIFIED", "") or "{}")
except json.JSONDecodeError:
    sys.exit("invalid FRAMEWORK_VERIFIED")
if not verified.get("commit") or not verified.get("version"):
    sys.exit("missing FRAMEWORK_VERIFIED (run the dev chain first)")
if dev_manifest.get("channel") != "dev":
    sys.exit("manifest is not a dev artifact")
if dev_manifest.get("version") != verified.get("version"):
    sys.exit("manifest version does not match verified record")
src_zip = os.path.join(proj, "build", dev_manifest["zip"])
if not os.path.isfile(src_zip):
    sys.exit("missing verified dev zip: " + src_zip)
src_bytes = open(src_zip, "rb").read()
src_sha = hashlib.sha256(src_bytes).hexdigest()
if src_sha != dev_manifest.get("sha256"):
    sys.exit("verified dev zip hash mismatch")
arts = verified.get("artifacts") or {}
if not any(k.endswith(dev_manifest["zip"]) and v == src_sha for k, v in arts.items()):
    sys.exit("verified record lacks the dev zip artifact hash")

with zipfile.ZipFile(src_zip) as zin:
    infos = zin.infolist()
    entries = [(info, zin.read(info.filename)) for info in infos]

names = [info.filename for info, _ in entries]
if mp_name not in names or man_name not in names:
    sys.exit("dev zip missing module.prop or manifest.sha256")

mp_text = None
for info, blob in entries:
    if info.filename == mp_name:
        mp_text = blob.decode("utf-8")
        break
assert mp_text is not None
mp_lines = mp_text.splitlines()
out_lines = []
for line in mp_lines:
    if line.startswith("version="):
        out_lines.append("version=" + version)
    elif line.startswith("versionCode="):
        out_lines.append("versionCode=" + str(code))
    else:
        out_lines.append(line)
if not any(l.startswith("version=") for l in out_lines) or not any(l.startswith("versionCode=") for l in out_lines):
    sys.exit("module.prop missing version fields")
mp_new = ("\n".join(out_lines) + "\n").encode("utf-8")

manifest_lines = []
for info, blob in entries:
    name = info.filename
    if info.is_dir() or name == man_name or name.startswith(meta_prefix):
        continue
    if name == mp_name:
        blob = mp_new
    h = hashlib.sha256(blob).hexdigest()
    manifest_lines.append((name, h))
manifest_text = "".join("%s  %s\n" % (h, n) for n, h in sorted(manifest_lines)).encode("utf-8")

manifest_info = next(info for info, _ in entries if info.filename == man_name)
os.makedirs(os.path.dirname(out_zip), exist_ok=True)
tmp_zip = out_zip + ".tmp"
with zipfile.ZipFile(tmp_zip, "w") as zout:
    for info, blob in entries:
        if info.filename == man_name:
            continue
        if info.filename == mp_name:
            blob = mp_new
        zout.writestr(info, blob)
    zout.writestr(manifest_info, manifest_text)
os.replace(tmp_zip, out_zip)
rel_sha = hashlib.sha256(open(out_zip, "rb").read()).hexdigest()
record = {
    "sourceZip": dev_manifest["zip"],
    "sourceVersion": verified.get("version"),
    "sourceSha256": src_sha,
    "verifiedCommit": verified.get("commit"),
    "verifiedBaseline": verified.get("baseline"),
    "releaseVersion": version,
    "releaseCode": code,
    "releaseZip": os.path.basename(out_zip),
    "releaseSha256": rel_sha,
    "changedEntries": [mp_name, man_name],
}
with open(prov_path, "w", encoding="utf-8") as f:
    json.dump(record, f, ensure_ascii=False)
print(rel_sha)
