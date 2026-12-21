#!/usr/bin/env bash
# SSH 远程项目原型的演示入口，用法见 README.md。
set -euo pipefail
cd "$(dirname "$0")"
case "${1:-claude}" in
  claude|codex) ./scripts/build.sh; ./scripts/agent-demo.py "${@:-claude}" ;;
  verify) shift; ./scripts/build.sh; ./scripts/verify.py "$@" ;;
  ui) ./scripts/build.sh; ./scripts/server-b.sh up; ./scripts/server-b.sh reset; ./scripts/desktop-env.sh prepare; ./scripts/desktop-env.sh run ;;
  ui-record) ./scripts/build.sh; ./scripts/server-b.sh up; ./scripts/server-b.sh reset; ./scripts/desktop-env.sh prepare; ./scripts/desktop-env.sh clean; ./scripts/ui-demo.py "${@:2}" ;;
  stop) ./scripts/server-b.sh down ;;
  *) echo "用法：$0 [claude|codex|verify|ui|ui-record|stop]"; exit 2 ;;
esac
