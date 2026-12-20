#!/usr/bin/env bash
# @behavior: assets-upload
# @requires: release-upsert
# @reads: none
# @writes: none
# @side-effect: yes
# @rollback: unpublish
# @idempotent: yes
# 资产上传：按资产并行（§8）；同名同大小跳过。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"

[ -s "$ZIP_PATH" ] || die "产物不存在" 10
UPLOAD_URL=$(sed -n '1p' "$FW_DIR/release-meta")
RID=$(sed -n '2p' "$FW_DIR/release-meta")
[ -n "$UPLOAD_URL" ] || die "无 upload_url" 30
TOKEN=$(tr -d '\r\n' < "$TOKEN_FILE")
AUTH=(-H "Authorization: token $TOKEN" -H "Accept: application/vnd.github+json")
API="https://api.github.com/repos/$REPO"

upload_one() {
  local src=$1 url=$2 meta=$3 name size existing
  name=$(basename "$src"); size=$(stat -c %s "$src")
  existing=$(python3 "$meta" "$name" 2>/dev/null || true)
  if [ "$existing" = "$size" ]; then echo "asset ok: $name"; return 0; fi
  local ids
  ids=$(python3 "$meta" "$name" ids 2>/dev/null || true)
  for id in $ids; do curl -fsS -X DELETE "${AUTH[@]}" "$API/releases/assets/$id" >/dev/null 2>&1 || true; done
  curl -fsS -X POST "${AUTH[@]}" -H "Content-Type: application/zip" \
    --data-binary @"$src" "$url?name=$name" >/dev/null 2>&1 || return 1
  echo "asset uploaded: $name"
}

# 刷新 release 资产清单到轻量索引（供并行上传查询）
curl -fsS "${AUTH[@]}" "$API/releases/$RID" > "$FW_DIR/release.json" 2>> "$FW_DIR/behavior.log" || die "拉取 release 失败" 30
python3 - "$FW_DIR/release.json" "$FW_DIR/assets.idx" <<'PY' || die "资产索引失败" 20
import json, sys
d = json.load(open(sys.argv[1], encoding="utf-8"))
with open(sys.argv[2], "w", encoding="utf-8") as f:
    for a in d.get("assets", []):
        f.write(f"{a.get('name','')}\t{a.get('size','')}\t{a.get('id','')}\n")
PY
cat > "$FW_DIR/asset-query.py" <<'PY'
import sys
idx, name = sys.argv[1], sys.argv[2]
mode = sys.argv[3] if len(sys.argv) > 3 else "size"
rows = [l.rstrip("\n").split("\t") for l in open(idx, encoding="utf-8")]
hit = [r for r in rows if r[0] == name]
if mode == "size":
    print(hit[0][1] if hit else "")
else:
    print(" ".join(r[2] for r in hit))
PY

# 当前工程只有一个资产（模块包）。多资产时按资产 fork 并行，各自写独立日志。
upload_one "$ZIP_PATH" "$UPLOAD_URL" "$FW_DIR/asset-query.py" >> "$FW_DIR/behavior.log" 2>&1 || die "上传失败" 30
emit "{\"assets\":\"$ZIP_NAME\"}"
