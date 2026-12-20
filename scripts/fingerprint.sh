#!/usr/bin/env bash
# @behavior: fingerprint
# @requires: resolve-version
# @reads: none
# @writes: none
# @side-effect: no
# @idempotent: yes
# 源码指纹比对，产出「哪些组件需重编」清单供 build 消费（§8）。
source "${FRAMEWORK_BOOTSTRAP:?runner 未注入}"
source "$FRAMEWORK_PROJECT/adapters/project.sh"

FP="$FW_DIR/fingerprint"
mkdir -p "$FP"
need() {
  local key=$1 out=$2; shift 2
  local cur old
  cur=$(find "$@" -type f 2>/dev/null | LC_ALL=C sort | xargs -r sha256sum 2>/dev/null | sha256sum | cut -d' ' -f1)
  old=$(cat "$FP/$key" 2>/dev/null || true)
  if [ "$cur" = "$old" ] && [ -s "$out" ]; then return 1; fi
  printf '%s\n' "$cur" > "$FP/$key.next"
  return 0
}

NEED="all"
if [ "$FRAMEWORK_CHANNEL" = dev ]; then
  WANT=""
  need core "$FRAMEWORK_PROJECT/core/src" "$FRAMEWORK_PROJECT/core/Cargo.toml" "$FRAMEWORK_PROJECT/core/Cargo.lock" && WANT="$WANT core"
  need web "$FRAMEWORK_PROJECT/web" && WANT="$WANT web"
  need auth "$FRAMEWORK_PROJECT/auth-app" && WANT="$WANT auth"
  NEED=${WANT:-none}
  [ -s "$FP/core.next" ] && mv "$FP/core.next" "$FP/core"
  [ -s "$FP/web.next" ] && mv "$FP/web.next" "$FP/web"
  [ -s "$FP/auth.next" ] && mv "$FP/auth.next" "$FP/auth"
fi
emit "{\"need\":\"$NEED\"}"
