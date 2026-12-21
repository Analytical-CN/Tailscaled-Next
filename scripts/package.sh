#!/usr/bin/env bash
# @behavior: package
# @requires: build
# @reads: none
# @writes: artifacts
# @side-effect: no
# @idempotent: yes
# 写 manifest（产物哈希），供 release 链溯源校验（§2 公开版测试追溯）。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"

[ -s "$ZIP_PATH" ] || die "产物不存在: $ZIP_PATH" 10
SHA=$(sha256sum "$ZIP_PATH" | cut -d' ' -f1)
mkdir -p "$FW_DIR"
python3 - "$MANIFEST" "$FRAMEWORK_VERSION" "$FRAMEWORK_CHANNEL" "$ZIP_NAME" "$SHA" "$FRAMEWORK_PROJECT" <<'PY' || die "manifest 写入失败" 20
import json, subprocess, sys
path, ver, ch, name, sha, proj = sys.argv[1:7]
commit = subprocess.run(["git", "-C", proj, "rev-parse", "HEAD"],
                        capture_output=True, text=True).stdout.strip()
json.dump({"version": ver, "channel": ch, "zip": name, "sha256": sha, "commit": commit},
          open(path, "w", encoding="utf-8"), ensure_ascii=False)
PY
REL=${ZIP_PATH#"$FRAMEWORK_PROJECT"/}
emit "{\"artifacts\":{\"$REL\":\"$SHA\"},\"zip\":\"$ZIP_NAME\",\"sha256\":\"$SHA\"}"
