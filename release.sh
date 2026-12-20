#!/usr/bin/env bash
# dev 发版链入口（规范 §0）：一次调用跑到底，stdout 只一行 JSON。
# 日志落 .framework/chain.log，--verbose 仅供人调试。
HERE=$(cd "$(dirname "$0")" && pwd)
exec python3 "$HOME/Data/FrameWork/发版链规范及其框架runner/runner.py" run dev --project "$HERE" "$@"
