#!/usr/bin/env bash
# 带 systemd-logind 的测试服务器：up | down | ip | root <命令>
set -euo pipefail
cd "$(dirname "$0")/.."; N=ora-gate-logind; M=$PWD/.run/mount
case "${1:-}" in
  up)
    docker image inspect $N >/dev/null 2>&1 || docker build -q -t $N gates/logind >/dev/null
    docker rm -f $N >/dev/null 2>&1 || true
    docker run -d --name $N --hostname server-l --cgroupns private --cap-add SYS_ADMIN --security-opt apparmor=unconfined \
      --tmpfs /run --tmpfs /run/lock --tmpfs /tmp --memory 512m --cpus 1 --stop-signal SIGRTMIN+3 -v "$M:/secrets:ro" $N >/dev/null
    for _ in $(seq 40); do docker exec $N systemctl is-active -q ssh systemd-logind 2>/dev/null && break; sleep 0.5; done; echo "$N: $($0 ip)" ;;
  down) docker rm -f $N ;;
  ip) docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' $N ;;
  root) shift; docker exec $N bash -c "$*" ;;
esac
