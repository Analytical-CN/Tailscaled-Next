#!/usr/bin/env bash
# 工程差异外置（规范 §5.7）：脚本内不出现本工程的路径、包名、远端地址。
# 由行为脚本 source；框架不读取本文件，改这里不影响框架公共库。

PROJECT_NAME="Tailscaled Next"
MODULE_ID="tailscaled-next"
AUTH_PKG="com.analyticalcn.tailscalednext"
REPO="Analytical-CN/Tailscaled-Next"
TOKEN_FILE="${TOKEN_FILE:-$HOME/Data/devkit/github-update/token.txt}"
DEVKIT="${DEVKIT:-$HOME/Data/devkit}"
ADB="${ADB:-$DEVKIT/bin/adb}"
DEVICE_ENV="$DEVKIT/env/device.env"
REMOTE_DIR_BASE="/sdcard/Download/Magisk"
ZIP_NAME="Tailscaled-Next-${FRAMEWORK_VERSION}.zip"
ZIP_PATH="$FRAMEWORK_PROJECT/build/$ZIP_NAME"
MODULE_TREE="$FRAMEWORK_PROJECT/build/module"
FW_DIR="$FRAMEWORK_PROJECT/.framework"
MANIFEST="$FW_DIR/manifest.json"

version_code() { python3 "$FRAMEWORK_PROJECT/adapters/version.py" code "$1"; }
