#!/usr/bin/env bash
# @behavior: release-upsert
# @requires: git-sync
# @reads: none
# @writes: none
# @side-effect: yes
# @rollback: unpublish
# @idempotent: yes
# 建/复用草稿 release（§8），先建草稿，附件校验通过再 publish。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"

[ -f "$TOKEN_FILE" ] || die "缺少 token" 20
TOKEN=$(tr -d '\r\n' < "$TOKEN_FILE")
[ -n "$TOKEN" ] || die "token 为空" 20
AUTH=(-H "Authorization: token $TOKEN" -H "Accept: application/vnd.github+json")
API="https://api.github.com/repos/$REPO"
RJ="$FW_DIR/release.json"

if curl -fsS "${AUTH[@]}" "$API/releases/tags/$FRAMEWORK_VERSION" > "$RJ" 2>> "$FW_DIR/behavior.log"; then
  log "release exists: $FRAMEWORK_VERSION"
else
  python3 - "$RJ" "$FRAMEWORK_VERSION" "$RELEASE_BODY" <<'PY' > "$FW_DIR/payload.json" || die "payload 生成失败" 20
import json, sys
print(json.dumps({"tag_name": sys.argv[2], "name": sys.argv[2],
                  "body": sys.argv[3], "draft": True, "prerelease": False}))
PY
  curl -fsS -X POST "${AUTH[@]}" -d @"$FW_DIR/payload.json" "$API/releases" > "$RJ" 2>> "$FW_DIR/behavior.log" || die "建草稿失败" 30
  printf '1\n' > "$FW_DIR/draft-created"
  log "草稿已建"
fi
python3 - "$RJ" > "$FW_DIR/release-meta" <<'PY' || die "解析 release 失败" 20
import json, sys
d = json.load(open(sys.argv[1], encoding="utf-8"))
print(d.get("upload_url", "").split("{")[0]); print(d.get("id", ""))
print("true" if d.get("draft") else "false")
PY
emit '{"release-upsert":"ok"}'
