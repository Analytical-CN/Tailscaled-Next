#!/usr/bin/env bash
# @behavior: commit
# @requires: package
# @reads: none
# @writes: git
# @side-effect: yes
# @rollback: rollback-commit
# @idempotent: yes
# 本地提交（不推 tag，tag 由框架统一打）。deploy 失败时框架逆序回滚到此（§8）。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"

SUBJECT="release: $PROJECT_NAME $FRAMEWORK_VERSION"
if [ "$(git -C "$FRAMEWORK_PROJECT" log -1 --pretty=%s 2>/dev/null || true)" = "$SUBJECT" ]; then
  log "commit 已存在: $SUBJECT"
else
  git -C "$FRAMEWORK_PROJECT" add -A >> "$FW_DIR/behavior.log" 2>&1 || die "git add 失败" 20
  if git -C "$FRAMEWORK_PROJECT" diff --cached --quiet; then
    log "无待提交变更"
  else
    git -C "$FRAMEWORK_PROJECT" commit -m "$SUBJECT" >> "$FW_DIR/behavior.log" 2>&1 || die "commit 失败" 20
  fi
fi
emit "{\"subject\":\"$SUBJECT\"}"
