#!/usr/bin/env bash
# @behavior: unpublish
# @reads: none
# @writes: none
# @side-effect: yes
# @rollback: unpublish
# @idempotent: yes
# 回滚：删除本次新建的草稿 release。幂等（无草稿标记则跳过）。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"

[ -f "$FW_DIR/draft-created" ] || { log "无草稿标记，跳过"; emit '{"rollback":"unpublish"}'; exit 0; }
[ -f "$FW_DIR/release-meta" ] || { log "无 release 元数据，跳过"; emit '{"rollback":"unpublish"}'; exit 0; }
RID=$(sed -n '2p' "$FW_DIR/release-meta")
TOKEN=$(tr -d '\r\n' < "$TOKEN_FILE" 2>/dev/null || true)
if [ -n "$RID" ] && [ -n "$TOKEN" ]; then
  curl -fsS -X DELETE -H "Authorization: token $TOKEN" \
    "https://api.github.com/repos/$REPO/releases/$RID" >> "$FW_DIR/behavior.log" 2>&1 || log "删除草稿失败"
fi
rm -f "$FW_DIR/draft-created"
emit '{"rollback":"unpublish"}'
