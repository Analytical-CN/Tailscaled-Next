#!/usr/bin/env bash
# Manual APK build (aapt2 + javac + d8 + zipalign + apksigner), no Gradle/network.
set -eu
BASE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$BASE/.." && pwd)
DEVKIT=${DEVKIT:-$HOME/Data/devkit}
SDK=${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$DEVKIT/toolchain/android-sdk}}
JAVA_HOME=${JAVA_HOME:-$DEVKIT/jdk/17}
export JAVA_HOME
PATH=$JAVA_HOME/bin:$PATH
export PATH

BT=""
for v in 35.0.0 34.0.0; do
  if [ -x "$SDK/build-tools/$v/aapt2" ]; then BT="$SDK/build-tools/$v"; break; fi
done
[ -n "$BT" ] || { echo "build-tools not found under $SDK" >&2; exit 1; }

ANDROID_JAR=""
for p in android-35 android-34; do
  if [ -f "$SDK/platforms/$p/android.jar" ]; then ANDROID_JAR="$SDK/platforms/$p/android.jar"; break; fi
done
[ -n "$ANDROID_JAR" ] || { echo "android.jar not found under $SDK" >&2; exit 1; }

OUT=${AUTH_OUT:-$ROOT/build/auth-app}
rm -rf "$OUT"
mkdir -p "$OUT/classes" "$OUT/gen"

KS="$BASE/debug.keystore"
if [ ! -f "$KS" ]; then
  "$JAVA_HOME/bin/keytool" -genkeypair -keystore "$KS" -storepass android -alias androiddebugkey \
    -keypass android -keyalg RSA -keysize 2048 -validity 10000 \
    -dname "CN=Android Debug,O=Android,C=US" >/dev/null 2>&1
fi

# AGPL-3.0 license text is distributed inside the APK assets as well.
cp "$ROOT/LICENSE" "$BASE/assets/LICENSE"
"$BT/aapt2" compile --dir "$BASE/res" -o "$OUT/res.zip"
"$BT/aapt2" link -o "$OUT/base.apk" -I "$ANDROID_JAR" \
  --manifest "$BASE/AndroidManifest.xml" \
  -A "$BASE/assets" \
  --java "$OUT/gen" "$OUT/res.zip"

mapfile -t SOURCES < <(find "$BASE/src/main/java" "$OUT/gen" -name '*.java' | sort)
"$JAVA_HOME/bin/javac" -source 8 -target 8 -Xlint:-options -encoding UTF-8 \
  -classpath "$ANDROID_JAR" -d "$OUT/classes" "${SOURCES[@]}"

mapfile -t CLASSES < <(find "$OUT/classes" -name '*.class' | sort)
"$BT/d8" --lib "$ANDROID_JAR" --min-api 26 --output "$OUT" "${CLASSES[@]}"

python3 - "$OUT/base.apk" "$OUT/classes.dex" "$OUT/unsigned.apk" <<'PY'
import sys, zipfile
src, dex, dst = sys.argv[1:4]
with zipfile.ZipFile(src) as zi, zipfile.ZipFile(dst, "w", zipfile.ZIP_DEFLATED) as zo:
    for item in zi.infolist():
        zo.writestr(item, zi.read(item.filename))
    zo.write(dex, "classes.dex")
PY

"$BT/zipalign" -f -p 4 "$OUT/unsigned.apk" "$OUT/aligned.apk"
"$BT/apksigner" sign --ks "$KS" --ks-pass pass:android --key-pass pass:android \
  --out "$OUT/tailscaled-next-auth.apk" "$OUT/aligned.apk"
"$BT/apksigner" verify "$OUT/tailscaled-next-auth.apk"
ls -l "$OUT/tailscaled-next-auth.apk"
