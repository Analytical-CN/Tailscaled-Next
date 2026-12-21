#!/usr/bin/env bash
# @behavior: git-sync
# @requires: verify-provenance
# @reads: none
# @writes: git
# @side-effect: yes
# @rollback: rollback-git-sync
# @idempotent: yes
# 同步代码与提交，不推 tag（§2 tag 由框架统一创建）。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"

git -C "$FRAMEWORK_PROJECT" add -A >> "$FW_DIR/behavior.log" 2>&1 || die "git add 失败" 20
if git -C "$FRAMEWORK_PROJECT" diff --cached --quiet; then
  log "nothing to commit"
else
  git -C "$FRAMEWORK_PROJECT" commit -m "release: $PROJECT_NAME $FRAMEWORK_VERSION" >> "$FW_DIR/behavior.log" 2>&1 || die "commit 失败" 20
fi
git -C "$FRAMEWORK_PROJECT" push "$GIT_REMOTE" "HEAD:$GIT_BRANCH" >> "$FW_DIR/behavior.log" 2>&1 || die "push 失败" 30
emit '{"git-sync":"ok"}'
