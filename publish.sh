#!/usr/bin/env bash
# release 上传链入口（规范 §0）：一次调用跑到底，stdout 只一行 JSON。
HERE=$(cd "$(dirname "$0")" && pwd)
exec python3 "$HOME/Data/FrameWork/发版链规范及其框架runner/runner.py" run release --project "$HERE" "$@"
