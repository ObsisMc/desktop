#!/bin/sh
# tauri-driver 只接受一个可执行文件，由它转到带好环境变量的启动脚本。
exec "$(dirname "$0")/desktop-env.sh" app
