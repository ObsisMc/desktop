# 轻量的 NFS 环境：软件在构建镜像时装好，运行时只用 QEMU 启动一个小内核（约 10 秒），不碰主机内核和 NFS 设置。
FROM alpine:3.21 AS root
RUN apk add --no-cache linux-virt nfs-utils python3 util-linux iproute2 cifs-utils samba procps bash findmnt setpriv coreutils \
 && adduser -D -s /bin/bash dev && mkdir -p /export && rm -rf /boot/initramfs* /usr/share/man
COPY init /init
RUN chmod +x /init && mkdir /out && cp /boot/vmlinuz-virt /out/ && depmod "$(ls /lib/modules)"
RUN cd / && find . -xdev \( -path ./proc -o -path ./sys -o -path ./dev -o -path ./out -o -path ./boot \) -prune -o -print | cpio -o -H newc 2>/dev/null | gzip -1 > /out/initrd
FROM alpine:3.21
RUN apk add --no-cache qemu-system-aarch64
COPY --from=root /out /vm
