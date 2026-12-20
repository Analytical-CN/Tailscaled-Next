#!/usr/bin/env bash
# @behavior: verify-assets
# @requires: assets-upload
# @reads: none
# @writes: none
# @side-effect: no
# @idempotent: no
# 重新拉远端资产清单，按哈希比对（§8）。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"

RID=$(sed -n '2p' "$FW_DIR/release-meta")
TOKEN=$(tr -d '\r\n' < "$TOKEN_FILE")
API="https://api.github.com/repos/$REPO"
curl -fsS -H "Authorization: token $TOKEN" -H "Accept: application/vnd.github+json" \
  "$API/releases/$RID" > "$FW_DIR/release.json" 2>> "$FW_DIR/behavior.log" || die "verify-assets 拉取失败" 30

SRC_JSON="$MANIFEST"
if [ "$FRAMEWORK_CHANNEL" = release ] && [ -s "$FW_DIR/release-source.json" ]; then
  SRC_JSON="$FW_DIR/release-source.json"
fi
WANT_SHA=$(python3 - "$SRC_JSON" <<'PY'
import json, sys
d = json.load(open(sys.argv[1], encoding="utf-8"))
print(d.get("releaseSha256") or d.get("sha256", ""))
PY
)
python3 - "$FW_DIR/release.json" "$ZIP_NAME" "$WANT_SHA" <<'PY' || die "verify-assets 哈希不匹配" 40
import json, sys
d = json.load(open(sys.argv[1], encoding="utf-8"))
name, want = sys.argv[2], sys.argv[3]
hit = [a for a in d.get("assets", []) if a.get("name") == name]
if not hit:
    sys.stderr.write("资产缺失: " + name + "\n"); sys.exit(1)
digest = (hit[0].get("digest") or "").lower()
if digest.startswith("sha256:") and digest[7:] != want:
    sys.stderr.write("远端哈希不符\n"); sys.exit(1)
PY
emit '{"verify-assets":"ok"}'
