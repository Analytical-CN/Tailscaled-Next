#!/usr/bin/env bash
# @behavior: publish
# @requires: verify-assets
# @reads: none
# @writes: none
# @side-effect: yes
# @rollback: unpublish
# @idempotent: yes
# 草稿转正式（§8）；publish 成功即链条成功，tag 由框架随后统一创建。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"

RID=$(sed -n '2p' "$FW_DIR/release-meta")
DRAFT=$(sed -n '3p' "$FW_DIR/release-meta")
TOKEN=$(tr -d '\r\n' < "$TOKEN_FILE")
API="https://api.github.com/repos/$REPO"
if [ "$DRAFT" = true ]; then
  curl -fsS -X PATCH -H "Authorization: token $TOKEN" -H "Accept: application/vnd.github+json" \
    -d '{"draft":false}' "$API/releases/$RID" >> "$FW_DIR/behavior.log" 2>&1 || die "publish 失败" 30
  log "published: $FRAMEWORK_VERSION"
else
  log "already published"
fi
rm -f "$FW_DIR/draft-created"
emit "{\"published\":\"$FRAMEWORK_VERSION\"}"
