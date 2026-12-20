#!/usr/bin/env bash
# 链条状态查询（规范 §0）：chain status [channel]，stdout 一行 JSON。
HERE=$(cd "$(dirname "$0")" && pwd)
exec python3 "$HOME/Data/FrameWork/发版链规范及其框架runner/runner.py" "${@:-status}" --project "$HERE"
