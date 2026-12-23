# 在小虚拟机里以 root 运行：搭 NFS 和 SMB，再用独立的网络命名空间充当第二台客户机。
# 第二台客户机有自己的主机名和网络，内核把它当成另一个 NFS 客户端，锁要经服务端裁决。
cat > /tmp/mounts.sh <<'M'
for d in v4 v3 v3n loc soft smb smbn; do mkdir -p /mnt/$d; done
mount -t nfs -o vers=4.2 10.9.0.1:/export/v4 /mnt/v4
mount -t nfs -o vers=3 10.9.0.1:/export/v3 /mnt/v3
mount -t nfs -o vers=3,nolock 10.9.0.1:/export/v3n /mnt/v3n
mount -t nfs -o vers=3,local_lock=flock 10.9.0.1:/export/loc /mnt/loc
mount -t nfs -o vers=4.2,soft,timeo=20,retrans=1 10.9.0.1:/export/soft /mnt/soft
o=username=dev,password=gate,uid=dev,gid=dev
mount -t cifs -o $o //10.9.0.1/g /mnt/smb; mount -t cifs -o $o,nobrl //10.9.0.1/n /mnt/smbn
M
cat > /tmp/c2.sh <<'M'
hostname gate-c2
mount -t tmpfs tmpfs /run; mount -t tmpfs tmpfs /var/lib/nfs; mkdir -p /run/rpcbind /var/lib/nfs/sm /var/lib/nfs/sm.bak; chown -R nobody /var/lib/nfs
rpcbind -w; rpc.statd --no-notify; bash /tmp/mounts.sh
echo $$ > /srv/c2.pid; exec sleep 99999
M
for m in nfs nfsd nfsv3 nfsv4 cifs veth; do modprobe $m; done
mount -t tmpfs tmpfs /export; mkdir -p /export/{v4,v3,v3n,loc,soft,smb,smbn} /srv/gate; chown dev:dev /export/* /srv/gate
n=0; for d in v4 v3 v3n loc soft; do n=$((n+1)); echo "/export/$d 10.9.0.0/24(rw,sync,no_subtree_check,insecure,fsid=$n)"; done > /etc/exports
ip netns add c2; ip link add v1 type veth peer name v2 netns c2; ip addr add 10.9.0.1/24 dev v1; ip link set v1 up
ip netns exec c2 ip addr add 10.9.0.2/24 dev v2; ip netns exec c2 ip link set v2 up; ip netns exec c2 ip link set lo up
mount -t nfsd nfsd /proc/fs/nfsd; mount -t rpc_pipefs p /var/lib/nfs/rpc_pipefs 2>/dev/null
# 只缩短启动后的宽限期；租约保持默认 90 秒。
echo 10 > /proc/fs/nfsd/nfsv4gracetime; sysctl -qw fs.nfs.nlm_grace_period=10
mkdir -p /var/lib/nfs/v4recovery /var/lib/nfs/nfsdcld; rpcbind -w; rpc.statd --no-notify; nfsdcld; exportfs -ra; rpc.nfsd 4; rpc.mountd
printf '[global]\nserver min protocol = SMB3\n[g]\npath=/export/smb\nread only=no\n[n]\npath=/export/smbn\nread only=no\n' > /etc/samba/smb.conf
printf 'gate\ngate\n' | smbpasswd -s -a dev >/dev/null; smbd -D; sleep 1
bash /tmp/mounts.sh; ip netns exec c2 unshare --uts --mount bash /tmp/c2.sh &
for _ in $(seq 40); do [ -s /srv/c2.pid ] && break; sleep 1; done
echo '== 第一台'; uname -r; grep -E ' /mnt/' /proc/mounts | cut -c1-230
echo '== 第二台'; nsenter -t "$(cat /srv/c2.pid)" -m -u sh -c 'hostname; grep -E " /mnt/" /proc/mounts | cut -d" " -f1-3'
sleep 8
