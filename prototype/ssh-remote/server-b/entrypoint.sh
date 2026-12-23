#!/bin/sh
# 密钥、公钥和密码都从 /secrets（只读挂载）读入，不进镜像、不进环境变量。
set -e
[ -f /etc/ssh/ssh_host_ed25519_key ] || ssh-keygen -q -t ed25519 -N '' -f /etc/ssh/ssh_host_ed25519_key
for u in dev ops; do printf '%s:%s\n' "$u" "$(cat /secrets/password)" | chpasswd; done
install -d -m 700 -o dev -g dev /home/dev/.ssh
install -m 600 -o dev -g dev /secrets/id_ed25519.pub /home/dev/.ssh/authorized_keys
if [ ! -d /data/app ]; then
  cp -r /opt/project /data/app && cd /data/app
  git init -q -b main && git add -A && git -c user.name=demo -c user.email=demo@example.invalid commit -qm init
  chown -R dev:dev /data/app
fi
exec /usr/sbin/sshd -D -e
