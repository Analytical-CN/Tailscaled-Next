#!/usr/bin/env bash
# 工程内构建实现（规范 §4 lib/）：原 scripts/build.sh 的实现，由 build 行为调用。
set -euo pipefail
BASE=$(cd "$(dirname "$0")/.." && pwd)
DEVKIT=${DEVKIT:-$HOME/Data/devkit}
VERSION=$(sed -n 's/^version=//p' "$BASE/module.prop" | head -n1)
export FRAMEWORK_PROJECT="${FRAMEWORK_PROJECT:-$BASE}"
export FRAMEWORK_VERSION="${FRAMEWORK_VERSION:-$VERSION}"
source "$BASE/adapters/project.sh"
BUILD="$FRAMEWORK_PROJECT/build"
MOD="$MODULE_TREE"
ZIP="$ZIP_PATH"

echo "== [1/5] Rust core (aarch64-linux-android, release)"
. "$DEVKIT/env/rust.env"
. "$DEVKIT/env/ndk.env"
CC=$(ls "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android*-clang | tail -1)
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC"
(cd "$BASE/core" && cargo build --release --target aarch64-linux-android)
NEXTD="$BASE/core/target/aarch64-linux-android/release/nextd"
file "$NEXTD" | grep -q "ARM aarch64" || { echo "nextd is not aarch64" >&2; exit 1; }

echo "== [2/5] Auth helper APK"
bash "$BASE/auth-app/build.sh" >/dev/null
APK="$BASE/build/auth-app/$AUTH_APK_NAME"
[ -f "$APK" ] || { echo "auth apk missing" >&2; exit 1; }

echo "== [3/5] Assemble module tree"
rm -rf "$MOD"
mkdir -p "$MOD/bin" "$MOD/tailscale/config" "$MOD/webroot/assets" "$MOD/auth" "$MOD/META-INF/com/google/android"
cp "$BASE/$META_TEMPLATE_DIR/update-binary" "$BASE/$META_TEMPLATE_DIR/updater-script" "$MOD/META-INF/com/google/android/"
cp "$BASE/module.prop" "$BASE/module.yaml" "$BASE/LICENSE" "$BASE/NOTICE" "$BASE/Tailscale-LICENSE.txt" "$MOD/"
cp "$BASE/customize.sh" "$BASE/service.sh" "$BASE/action.sh" "$BASE/uninstall.sh" "$BASE/control.sh" "$BASE/hotinstall.sh" "$BASE/skip_mount" "$MOD/"
cp "$NEXTD" "$MOD/bin/nextd"
cp "$BASE/vendor/tailscale-arm64" "$MOD/bin/tailscale"
cp "$BASE/vendor/tailscaled-arm64" "$MOD/bin/tailscaled"
cp "$BASE/vendor/VERSION.txt" "$MOD/engine-version"
cp "$BASE/tailscale/config/module.conf" "$MOD/tailscale/config/"
cp "$BASE/web/index.html" "$MOD/webroot/index.html"
cp "$BASE/web/assets/"* "$MOD/webroot/assets/"
cp "$APK" "$MOD/auth/$AUTH_APK_NAME"

(cd "$BASE" && sha256sum -c vendor/upstream-sha256.txt >/dev/null) || {
  echo "vendor engine hash mismatch" >&2; exit 1;
}

chmod 0755 "$MOD"/bin/* "$MOD"/customize.sh "$MOD"/service.sh "$MOD"/action.sh "$MOD"/uninstall.sh "$MOD"/control.sh "$MOD"/hotinstall.sh
chmod 0644 "$MOD/module.prop" "$MOD/engine-version" "$MOD/webroot/index.html" "$MOD"/webroot/assets/*

echo "== [4/5] Manifest + ZIP"
( cd "$MOD" && find . -type f ! -name manifest.sha256 ! -path './META-INF/*' | sed 's|^\./||' | sort | xargs sha256sum > manifest.sha256 )
rm -f "$ZIP"
( cd "$MOD" && zip -qr9 "$ZIP" . -x manifest.sha256 )
( cd "$MOD" && zip -q9 "$ZIP" manifest.sha256 )
echo "== [5/5] Done: $ZIP"
