#!/usr/bin/env bash
# @behavior: rollback-commit
# @reads: none
# @writes: git
# @side-effect: yes
# @rollback: rollback-commit
# @idempotent: yes
# 回滚 commit：撤销本次发版提交，恢复 module.prop。幂等（无匹配提交则跳过）。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"

SUBJECT="release: $PROJECT_NAME $FRAMEWORK_VERSION"
if [ "$(git -C "$FRAMEWORK_PROJECT" log -1 --pretty=%s 2>/dev/null || true)" = "$SUBJECT" ]; then
  PRE=$(git -C "$FRAMEWORK_PROJECT" rev-parse HEAD~1 2>/dev/null || true)
  [ -n "$PRE" ] && git -C "$FRAMEWORK_PROJECT" reset --soft "$PRE" >/dev/null 2>&1 || true
  git -C "$FRAMEWORK_PROJECT" reset HEAD -- . >/dev/null 2>&1 || true
  log "已回滚 commit: $SUBJECT"
else
  log "无匹配 commit，跳过"
fi
emit '{"rollback":"rollback-commit"}'
