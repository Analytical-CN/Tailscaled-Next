#!/usr/bin/env bash
# 工程差异外置（规范 §5.7）：脚本内不出现本工程的路径、包名、远端地址。
# 由行为脚本 source；框架不读取本文件，改这里不影响框架公共库。

PROJECT_NAME="Tailscaled Next"
ZIP_PREFIX="Tailscaled-Next"
MODULE_ID="tailscaled-next"
LEGACY_MODULE_ID="kernelsu-tailscaled"
AUTH_PKG="com.analyticalcn.tailscalednext"
AUTH_APK_NAME="tailscaled-next-auth.apk"
REPO="Analytical-CN/Tailscaled-Next"
TOKEN_FILE="${TOKEN_FILE:-$HOME/Data/devkit/github-update/token.txt}"
DEVKIT="${DEVKIT:-$HOME/Data/devkit}"
ADB="${ADB:-$DEVKIT/bin/adb}"
DEVICE_ENV="$DEVKIT/env/device.env"
REMOTE_DIR_BASE="/sdcard/Download/Magisk"
ZIP_NAME="${ZIP_PREFIX}-${FRAMEWORK_VERSION}.zip"
ZIP_PATH="$FRAMEWORK_PROJECT/build/$ZIP_NAME"
MODULE_TREE="$FRAMEWORK_PROJECT/build/module"
FW_DIR="$FRAMEWORK_PROJECT/.framework"
MANIFEST="$FW_DIR/manifest.json"

# 打包与设备侧路径常量（行为脚本不硬编码工程特有路径/包名/远端/分支）
MODULE_DIR="/data/adb/modules/$MODULE_ID"
MODULE_PROP_REL="module.prop"
ARCHIVE_MANIFEST="manifest.sha256"
ARCHIVE_META_PREFIX="META-INF/"
RELEASE_WHITELIST="module.prop manifest.sha256"
GIT_REMOTE="${GIT_REMOTE:-origin}"
GIT_BRANCH="${GIT_BRANCH:-main}"
RELEASE_BODY="See CHANGELOG.md"
DEVICE_BACKUP_GLOB="/data/local/tmp/tsnext-backup-r*"
META_TEMPLATE_DIR="lib/module/META-INF/com/google/android"

version_code() { python3 "$FRAMEWORK_PROJECT/adapters/version.py" code "$1"; }
