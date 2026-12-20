#!/usr/bin/env bash
# @behavior: rollback-git-sync
# @reads: none
# @writes: git
# @side-effect: yes
# @rollback: rollback-git-sync
# @idempotent: yes
# 回滚 git-sync：本地撤销本次 release 提交（远端已 push 不可自动撤销，记审计）。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"

SUBJECT="release: $PROJECT_NAME $FRAMEWORK_VERSION"
if [ "$(git -C "$FRAMEWORK_PROJECT" log -1 --pretty=%s 2>/dev/null || true)" = "$SUBJECT" ]; then
  PRE=$(git -C "$FRAMEWORK_PROJECT" rev-parse HEAD~1 2>/dev/null || true)
  [ -n "$PRE" ] && git -C "$FRAMEWORK_PROJECT" reset --soft "$PRE" >/dev/null 2>&1 || true
  log "本地已撤销；远端 push 需人工处理"
else
  log "无匹配提交，跳过"
fi
emit '{"rollback":"rollback-git-sync"}'
