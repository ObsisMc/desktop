# 测试用的"离线服务器 B"：Debian + sshd + python3。只在构建镜像时联网，运行时放在内部网络里。
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends openssh-server python3 git procps curl ca-certificates \
 && rm -rf /var/lib/apt/lists/* /etc/ssh/ssh_host_* && mkdir -p /run/sshd /data \
 && useradd -m -s /bin/bash dev && useradd -m -s /bin/bash ops
COPY sshd_config /etc/ssh/sshd_config
COPY entrypoint.sh /entrypoint.sh
COPY project /opt/project
# 故意让登录 shell 输出杂音，检验引导脚本能不能跳过。
RUN sed -i '1i echo "欢迎登录 server-b（这行来自 .bashrc）"' /home/dev/.bashrc && chmod +x /entrypoint.sh
CMD ["/entrypoint.sh"]
