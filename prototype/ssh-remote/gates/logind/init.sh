# 私有的 cgroup 命名空间默认只读；systemd 要能写自己这一棵，看不到也碰不到主机的。
set -e
mount -o remount,rw /sys/fs/cgroup
ssh-keygen -A >/dev/null
install -d -m 700 -o dev -g dev /home/dev/.ssh; install -m 600 -o dev -g dev /secrets/id_ed25519.pub /home/dev/.ssh/authorized_keys
exec /sbin/init
