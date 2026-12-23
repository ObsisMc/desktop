#!/usr/bin/env bash
# 普通账号能不能看出服务器会在登出时清理进程：真实 SSH 登录后运行执行器的只读探测。
cd "$(dirname "$0")/.."; gates/logind.sh up >/dev/null; IP=$(gates/logind.sh ip); H=target/$(uname -m)-unknown-linux-musl/release/ora-remote-helper
docker cp -q $H ora-gate-logind:/usr/local/bin/h; docker cp -q $H ora-ssh-proto-b:/usr/local/bin/h
probe() { ssh -i .run/secrets/id_ed25519 -F none -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR "dev@$1" 'h probe' | grep -o '"logout":{[^}]*}'; }
for c in 'KillUserProcesses=no' 'KillUserProcesses=yes' 'KillUserProcesses=yes\nKillExcludeUsers=root dev' 'KillUserProcesses=yes\nKillOnlyUsers=ops'; do
  gates/logind.sh root "mkdir -p /etc/systemd/logind.conf.d; printf '[Login]\n$c\n' > /etc/systemd/logind.conf.d/gate.conf; systemctl restart systemd-logind"
  echo "$c → $(probe "$IP")"
done
echo "没有 logind 的服务器 → $(probe "$(scripts/server-b.sh ip)")"
gates/logind.sh down >/dev/null
