#!/usr/bin/env bash
# Build Tailscaled Next: Rust core (arm64) + auth helper APK + module tree + ZIP.
set -euo pipefail
BASE=$(cd "$(dirname "$0")/.." && pwd)
ROOT=$(cd "$BASE/.." && pwd)
DEVKIT=${DEVKIT:-$HOME/Data/devkit}
BUILD="$BASE/build"
MOD="$BUILD/module"
VERSION=$(sed -n 's/^version=//p' "$BASE/module.prop" | head -n1)
ZIP="$BUILD/Tailscaled-Next-${VERSION}.zip"

echo "== [1/5] Rust core (aarch64-linux-android, release)"
. "$DEVKIT/env/rust.env"
. "$DEVKIT/env/ndk.env"
CC=$(ls "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android*-clang | tail -1)
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC"
(cd "$BASE/core" && cargo build --release --target aarch64-linux-android)
NEXTD="$BASE/core/target/aarch64-linux-android/release/nextd"
TSUN="$BASE/core/target/aarch64-linux-android/release/tsnext-tun"
file "$NEXTD" | grep -q "ARM aarch64" || { echo "nextd is not aarch64" >&2; exit 1; }
file "$TSUN" | grep -q "ARM aarch64" || { echo "tsnext-tun is not aarch64" >&2; exit 1; }

echo "== [2/5] Auth helper APK"
bash "$BASE/auth-app/build.sh" >/dev/null
APK="$BASE/build/auth-app/tailscaled-next-auth.apk"
[ -f "$APK" ] || { echo "auth apk missing" >&2; exit 1; }

echo "== [3/5] Assemble module tree"
rm -rf "$MOD"
mkdir -p "$MOD/bin" "$MOD/tailscale/config" "$MOD/webroot/assets" "$MOD/auth" "$MOD/META-INF/com/google/android"
cp "$ROOT/Kernelsu-Tailscaled/META-INF/com/google/android/update-binary" "$ROOT/Kernelsu-Tailscaled/META-INF/com/google/android/updater-script" "$MOD/META-INF/com/google/android/"
cp "$BASE/module.prop" "$BASE/module.yaml" "$BASE/LICENSE" "$BASE/NOTICE" "$BASE/Tailscale-LICENSE.txt" "$MOD/"
cp "$BASE/customize.sh" "$BASE/service.sh" "$BASE/action.sh" "$BASE/uninstall.sh" "$BASE/control.sh" "$BASE/skip_mount" "$MOD/"
cp "$NEXTD" "$MOD/bin/nextd"
cp "$TSUN" "$MOD/bin/tsnext-tun"
cp "$BASE/vendor/tailscale-arm64" "$MOD/bin/tailscale"
cp "$BASE/vendor/tailscaled-arm64" "$MOD/bin/tailscaled"
cp "$BASE/vendor/VERSION.txt" "$MOD/engine-version"
cp "$BASE/tailscale/config/module.conf" "$MOD/tailscale/config/"
cp "$BASE/web/index.html" "$MOD/webroot/index.html"
cp "$BASE/web/assets/app.js" "$BASE/web/assets/logic.js" "$BASE/web/assets/style.css" "$MOD/webroot/assets/"
cp "$APK" "$MOD/auth/tailscaled-next-auth.apk"

# Verify the bundled Tailscale engine payload matches the pinned upstream hashes.
(cd "$BASE" && sha256sum -c vendor/upstream-sha256.txt >/dev/null) || {
  echo "vendor engine hash mismatch" >&2; exit 1
}

chmod 0755 "$MOD"/bin/* "$MOD"/customize.sh "$MOD"/service.sh "$MOD"/action.sh "$MOD"/uninstall.sh "$MOD"/control.sh
chmod 0644 "$MOD/module.prop" "$MOD/engine-version" "$MOD"/webroot/index.html "$MOD"/webroot/assets/*

echo "== [4/5] Manifest + ZIP"
( cd "$MOD" && find . -type f ! -name manifest.sha256 | sed 's|^\./||' | sort | xargs sha256sum > manifest.sha256 )
rm -f "$ZIP"
( cd "$MOD" && zip -qr9 "$ZIP" . -x manifest.sha256 )
# include manifest in the zip as well
( cd "$MOD" && zip -q9 "$ZIP" manifest.sha256 )
ls -lh "$ZIP"
sha256sum "$ZIP"
echo "== [5/5] Done: $ZIP"
