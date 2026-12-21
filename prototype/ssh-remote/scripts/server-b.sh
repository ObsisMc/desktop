#!/usr/bin/env bash
# 管理测试服务器 B：up | down | reset | ip | logs | exec
set -euo pipefail
cd "$(dirname "$0")/.."
# INSTANCE 可再起一台互不影响的 B，例如 INSTANCE=-net。
I=${INSTANCE:-}; IMG=ora-ssh-proto-b; NAME=ora-ssh-proto-b$I; NET=ora-ssh-proto-net$I; RUN=$PWD/.run
# 指定小网段，不占用 Docker 默认地址池（那里只有几十个名额）。
case "$I" in "") SUB=10.231.71 ;; -net) SUB=10.231.72 ;; *) SUB=10.231.73 ;; esac
ip() { docker container inspect -f "{{(index .NetworkSettings.Networks \"$NET\").IPAddress}}" $NAME; }
case "${1:-}" in
  up)
    mkdir -p "$RUN/secrets"; chmod 700 "$RUN" "$RUN/secrets"
    [ -f "$RUN/secrets/id_ed25519" ] || ssh-keygen -q -t ed25519 -N '' -C ora-ssh-proto -f "$RUN/secrets/id_ed25519"
    [ -f "$RUN/secrets/password" ] || (umask 077; head -c 18 /dev/urandom | base64 | tr -d '\n' > "$RUN/secrets/password")
    mkdir -p "$RUN/mount"; chmod 700 "$RUN/mount"
    cp "$RUN/secrets/id_ed25519.pub" "$RUN/secrets/password" "$RUN/mount/"
    docker image inspect $IMG >/dev/null 2>&1 || docker build -q -t $IMG server-b >/dev/null
    # --internal：没有出网的路由，也没有对外 DNS。
    docker network inspect $NET >/dev/null 2>&1 || docker network create --internal --subnet $SUB.0/28 $NET >/dev/null
    if docker container inspect $NAME >/dev/null 2>&1; then docker start $NAME >/dev/null
    else docker run -d --init --name $NAME --hostname server-b --network $NET --ip $SUB.2 --memory 512m --cpus 1 \
      -v "$RUN/mount:/secrets:ro" $IMG >/dev/null; fi
    for _ in $(seq 50); do (exec 3<>"/dev/tcp/$(ip)/22") 2>/dev/null && break; sleep 0.2; done
    echo "server-b: $(ip):22" ;;
  down) docker rm -f $NAME >/dev/null 2>&1 || true; docker network rm $NET >/dev/null 2>&1 || true; echo "已删除 $NAME 和 $NET（镜像 $IMG 保留，可用 docker rmi $IMG 删除）" ;;
  reset) docker exec -u dev $NAME sh -c 'cd /data/app && git checkout -q -- . && git clean -fdq'; echo "项目已还原" ;;
  ip) ip ;;
  stop) docker stop -t 1 $NAME >/dev/null ;;
  cut) docker network disconnect $NET $NAME ;;
  uncut) docker network connect --ip $SUB.2 $NET $NAME ;;
  logs) docker logs $NAME 2>&1 ;;
  exec) shift; docker exec -u dev -w /data/app $NAME "$@" ;;
  *) echo "用法：$0 up|down|reset|ip|logs|exec"; exit 2 ;;
esac
