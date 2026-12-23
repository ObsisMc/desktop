#!/usr/bin/env bash
# 门禁：主目录在网络文件系统上时，文件锁是否可靠。整个环境在一个小虚拟机里，跑完就关机。
# 用法：locks.sh [local v4 v3 v3n loc smb smbn]   逐种挂载检查，不写就全跑
#       locks.sh faults [cut-v4 cut-v3 server]    持锁的机器断网、NFS 服务端停止
set -euo pipefail
cd "$(dirname "$0")/.."
docker image inspect ora-gate-nfs >/dev/null 2>&1 || docker build -q -t ora-gate-nfs gates/nfs >/dev/null
name=${1:-all}; W=$PWD/.run/nfs-$name; rm -rf "$W"; mkdir -p "$W"
cp gates/locks-setup.sh gates/locks-in-vm.py gates/locks-faults.py "$W/"
cp "target/$(uname -m)-unknown-linux-musl/release/ora-remote-helper" "$W/ora-gate-helper"
script=locks-in-vm.py; case $name in faults) script=locks-faults.py; shift ;; debug) script=debug.py; shift; cp .run/debug.py "$W/" ;; esac
echo "cp /w/ora-gate-helper /usr/local/bin/; chmod 755 /usr/local/bin/ora-gate-helper; . /w/locks-setup.sh; python3 -u /w/$script $*" > "$W/run.sh"
docker run --rm --name "ora-gate-nfs-$name" --cpus 1.3 --memory 1400m --user "$(id -u):$(id -g)" -v "$W:/w" ora-gate-nfs \
  qemu-system-aarch64 -machine virt -accel tcg -cpu cortex-a72 -smp 2 -m 1100 -nographic -no-reboot -kernel /vm/vmlinuz-virt -initrd /vm/initrd \
  -append 'console=ttyAMA0 quiet panic=-1 rdinit=/init' -nic none -virtfs local,path=/w,mount_tag=w,security_model=none > "$W/console.log" 2>&1
cat "$W/out.log"
