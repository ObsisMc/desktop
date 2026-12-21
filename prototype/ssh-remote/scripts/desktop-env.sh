#!/usr/bin/env bash
# 准备 desktop 演示环境，并在前台运行应用。数据、插件都放在 .run/desktop，不碰真实的 ~/.ora。
# 用法：desktop-env.sh prepare | run | app | clean
set -euo pipefail
cd "$(dirname "$0")/.."; ROOT=$PWD; D=$ROOT/.run/desktop
W=$(cd "$ROOT/../.." && pwd)
# 两个插件包要自己下载，用环境变量指定位置。
CLAUDE_ORAX=${CLAUDE_ORAX:-$ROOT/.run/dl/claude.orax}
CODEX_ORAX=${CODEX_ORAX:-$ROOT/.run/dl/codex.orax}
case "${1:-}" in
  prepare)
    mkdir -p "$D"/{data,home,xdg}
    install_plugin() { local to="$D/home/plugins/installed/official/$1/$2"; [ -d "$to" ] || { mkdir -p "$to"; unzip -q "$3" -d "$to"; }; }
    install_plugin ora-space.claude 0.4.5 "$CLAUDE_ORAX"
    install_plugin ora-space.codex 0.3.14 "$CODEX_ORAX" ;;
  app)
    export ORA_HOME_DIR=$D/home ORA_DATA_DIR=$D/data XDG_DATA_HOME=$D/xdg ORA_REMOTE_TRACE=1
    # 不读取用户自己的 ~/.ssh/config；想用自己的配置时去掉这一行。
    export ORA_SSH_CONFIG=/dev/null
    for v in $(env | grep -oE '^(CLAUDE[A-Z_]*|AI_AGENT)=' | tr -d =); do unset "$v"; done
    exec "$W/target/debug/ora-desktop" ;;
  run)
    # 首次编译 desktop 约 10 分钟，之后是增量。
    (cd "$W" && CARGO_BUILD_JOBS=3 cargo build -p ora-desktop)
    # 开发模式：前端由 vite 提供（端口 1420），窗口关闭后一起停止。
    (cd "$W/apps/desktop" && exec deno task dev) & VITE=$!
    trap 'kill $VITE 2>/dev/null' EXIT
    for _ in $(seq 60); do (exec 3<>/dev/tcp/127.0.0.1/1420) 2>/dev/null && break; sleep 0.5; done
    "$ROOT/scripts/desktop-env.sh" app ;;
  clean) rm -rf "$D/data" "$D/xdg" ;;
  *) echo "用法：$0 prepare|run|app|clean"; exit 2 ;;
esac
