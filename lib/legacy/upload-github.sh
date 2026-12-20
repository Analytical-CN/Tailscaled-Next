#!/usr/bin/env bash
# GitHub 上传链：更新仓库 + 上传 Release。
# 与本地发版链分离；已做过的提交/标签/资产自动忽略。
set -euo pipefail

BASE=$(cd "$(dirname "$0")/.." && pwd)
DEVKIT=${DEVKIT:-$HOME/Data/devkit}
REPO=${REPO:-Analytical-CN/Tailscaled-Next}
TOKEN_FILE=${TOKEN_FILE:-$DEVKIT/github-update/token.txt}
API="https://api.github.com/repos/$REPO"

printf '发布前检查：CHANGELOG 已写？README 版本与说明已更新？WebUI About 已同步？已做过的忽略。\n'

mkdir -p "$BASE/temp"
LOG_FILE="$BASE/temp/upload-github.log.$$"
: > "$LOG_FILE"

on_exit() {
  rc=$?
  trap - EXIT
  if [ "$rc" -ne 0 ]; then
    printf 'github upload failed rc=%s\n' "$rc"
    if [ -s "$LOG_FILE" ]; then cat "$LOG_FILE"; fi
  fi
  rm -f "$RELEASE_JSON" "$LOG_FILE"
  exit "$rc"
}
RELEASE_JSON="$BASE/temp/github-release.$$.json"
trap on_exit EXIT

log()  { printf '%s\n' "$*" >> "$LOG_FILE"; }
fail() { log "ERROR: $*"; exit 1; }
run()  { log "+ $*"; "$@" >> "$LOG_FILE" 2>&1; }

command -v python3 >/dev/null 2>&1 || fail "缺少 python3"
command -v curl >/dev/null 2>&1 || fail "缺少 curl"
[ -f "$TOKEN_FILE" ] || fail "缺少 token: $TOKEN_FILE"
TOKEN=$(tr -d '\r\n' < "$TOKEN_FILE")
[ -n "$TOKEN" ] || fail "token 为空"

VERSION=$(sed -n 's/^version=//p' "$BASE/module.prop" | head -n1)
VERSION_CODE=$(sed -n 's/^versionCode=//p' "$BASE/module.prop" | head -n1)
case "$VERSION" in ''|*[!A-Za-z0-9._-]*) fail "version 非法: $VERSION" ;; esac
case "$VERSION_CODE" in ''|*[!0-9]*) fail "versionCode 非法: $VERSION_CODE" ;; esac

ZIP="$BASE/build/Tailscaled-Next-$VERSION.zip"
[ -f "$ZIP" ] || fail "缺少安装包: $ZIP（先跑 scripts/release.sh）"
ZIP_NAME=$(basename "$ZIP")
ZIP_SIZE=$(stat -c %s "$ZIP")

# update.json 与当前模块版本对齐；属于 GitHub 链，不放在本地发版链里。
python3 - "$VERSION" "$VERSION_CODE" "$REPO" "$BASE/update.json" <<'PY' || fail "update.json 写入失败"
import json, sys
version, code, repo, path = sys.argv[1], int(sys.argv[2]), sys.argv[3], sys.argv[4]
data = {
    "version": version,
    "versionCode": code,
    "zipUrl": f"https://github.com/{repo}/releases/download/{version}/Tailscaled-Next-{version}.zip",
    "changelog": f"https://raw.githubusercontent.com/{repo}/main/CHANGELOG.md",
}
with open(path, "w", encoding="utf-8") as f:
    json.dump(data, f, ensure_ascii=False, indent=2)
    f.write("\n")
PY

# ---- 仓库更新 ----
run git -C "$BASE" add -A
if git -C "$BASE" diff --cached --quiet; then
  log "nothing to commit"
else
  run git -C "$BASE" commit -m "release: Tailscaled Next $VERSION"
fi
run git -C "$BASE" push origin HEAD:main

if git -C "$BASE" rev-parse -q --verify "refs/tags/$VERSION" >/dev/null 2>&1; then
  log "local tag exists: $VERSION"
else
  run git -C "$BASE" tag "$VERSION"
fi
if [ -z "$(git -C "$BASE" ls-remote --tags origin "refs/tags/$VERSION" 2>>"$LOG_FILE")" ]; then
  run git -C "$BASE" push origin "$VERSION"
else
  log "remote tag exists: $VERSION"
fi

# ---- Release ----
AUTH=(-H "Authorization: token $TOKEN" -H "Accept: application/vnd.github+json" -H "X-GitHub-Api-Version: 2022-11-28")
if curl -fsS "${AUTH[@]}" "$API/releases/tags/$VERSION" > "$RELEASE_JSON" 2>> "$LOG_FILE"; then
  log "release exists: $VERSION"
else
  payload=$(python3 -c 'import json,sys; print(json.dumps({"tag_name":sys.argv[1],"name":sys.argv[1],"body":"See CHANGELOG.md","draft":False,"prerelease":True}))' "$VERSION")
  curl -fsS -X POST "${AUTH[@]}" -d "$payload" "$API/releases" > "$RELEASE_JSON" 2>> "$LOG_FILE" || fail "创建 release 失败"
  log "release created: $VERSION"
fi

UPLOAD_URL=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1], encoding="utf-8"))["upload_url"].split("{")[0])' "$RELEASE_JSON")
EXISTING_SIZE=$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1], encoding="utf-8")); print(next((str(a.get("size","")) for a in d.get("assets",[]) if a.get("name")==sys.argv[2]), ""))' "$RELEASE_JSON" "$ZIP_NAME")
ASSET_IDS=$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1], encoding="utf-8")); print("\n".join(str(a["id"]) for a in d.get("assets",[]) if a.get("name")==sys.argv[2]))' "$RELEASE_JSON" "$ZIP_NAME")

if [ "$EXISTING_SIZE" = "$ZIP_SIZE" ]; then
  log "asset ok: $ZIP_NAME"
else
  for asset_id in $ASSET_IDS; do
    curl -fsS -X DELETE "${AUTH[@]}" "$API/releases/assets/$asset_id" >> "$LOG_FILE" 2>&1 || fail "删除旧资产失败: $asset_id"
  done
  curl -fsS -X POST "${AUTH[@]}" -H "Content-Type: application/zip" \
    --data-binary @"$ZIP" "$UPLOAD_URL?name=$ZIP_NAME" >> "$LOG_FILE" 2>&1 || fail "上传资产失败"
  log "asset uploaded: $ZIP_NAME"
fi

printf 'github ok version=%s release=%s asset=%s\n' "$VERSION" "$VERSION" "$ZIP_NAME"
