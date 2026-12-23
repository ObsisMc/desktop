# 在测试服务器 B 的镜像上加 systemd 和 logind，登录走 PAM，与常见 Linux 服务器一致。
FROM ora-ssh-proto-b
RUN apt-get update && apt-get install -y --no-install-recommends systemd systemd-sysv dbus libpam-systemd iproute2 && rm -rf /var/lib/apt/lists/* \
 && sed -i 's/^UsePAM no/UsePAM yes/' /etc/ssh/sshd_config && systemctl enable ssh dbus \
 && systemctl mask systemd-udevd systemd-udev-trigger systemd-sysctl systemd-modules-load systemd-timesyncd apt-daily.timer apt-daily-upgrade.timer getty.target console-getty
COPY init.sh /init.sh
CMD ["/bin/sh", "/init.sh"]
