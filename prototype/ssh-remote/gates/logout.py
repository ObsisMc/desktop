#!/usr/bin/env python3
"""门禁：登出时清理用户进程的服务器（systemd-logind KillUserProcesses=yes）。
真实 SSH 登录 gates/logind.sh 的容器（完整的 systemd + logind + PAM），走原型的远程工具；docker exec 只用来旁观。
用法：logout.py [no|yes]...   默认先跑对照组 no，再跑 yes"""
import json, os, re, signal, subprocess, sys, time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "scripts"))
import verify
from verify import Host, ROOT, server

VM = str(ROOT / "gates/logind.sh")
LOG = []
os.environ["ORA_CALL_BUDGET"] = "2"  # 前台命令 2 秒后就转成任务编号；background 的命令没有时限，这里要测时限


def root(cmd):
    for _ in range(4):  # 偶尔失败时重试
        r = subprocess.run([VM, "root", cmd], capture_output=True, text=True)
        if r.returncode != 255: break
    return (r.stdout + r.stderr).strip()


def note(text):
    LOG.append(text); print(text, flush=True)


def job(t):
    m = re.search(r"任务编号：(\w+)", t)
    return m.group(1) if m else None


def alive(marker):
    """旁观：命令和它的监护进程各在不在。按操作标记认，不靠名字猜。"""
    out = root(f"ps -eo pid,sid,stat,args | grep -E '{marker}' | grep -v grep; echo --; ps -eo pid,args | grep '[s]upervise /home/dev'; true")
    cmd, sup = out.split("--")
    return bool(cmd.strip()), len(sup.strip().splitlines())


def run(kill):
    root(f"mkdir -p /etc/systemd/logind.conf.d; printf '[Login]\\nKillUserProcesses={kill}\\n' > /etc/systemd/logind.conf.d/gate.conf; systemctl restart systemd-logind; rm -rf /home/dev/.ora-remote /home/dev/m; install -d -o dev -g dev /home/dev/m")
    ip = subprocess.check_output([VM, "ip"], text=True).strip()
    h = Host(f"logout-{kill}", [server("vm", ip)], [("a", "vm", "/home/dev")])
    note(f"\n==== KillUserProcesses={kill} ====\n{h.out}")
    t, _, _ = h.call("a", "remote_exec", command="cat /proc/self/cgroup; busctl get-property org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager KillUserProcesses KillOnlyUsers KillExcludeUsers; loginctl show-user dev -p Linger")
    note("普通账号能不能看出来：\n" + t)

    note("\n-- 1. 强制断开 ssh，命令运行中")
    bg = lambda c, **a: job(h.call("a", "remote_exec", command=c, **a)[0])
    normal = bg("echo begin; for i in $(seq 41); do echo $i >> ~/m/normal; sleep 1; done; echo end; exit 3")
    timed = bg("sleep 7001", timeout_sec=15)
    stubborn = bg("trap '' TERM HUP INT; for i in $(seq 7002); do echo $i >> ~/m/stubborn; sleep 1; done", timeout_sec=30)
    time.sleep(2)
    note(f"断开前：{[alive(m) for m in ('m/normal', 'sleep 7001', 'm/stubborn')]}（命令在不在，监护进程总数）")
    t0 = time.time(); os.kill(h.ssh_pid(), signal.SIGKILL); time.sleep(4)
    note(f"断开 {time.time() - t0:.0f} 秒后：{[alive(m) for m in ('m/normal', 'sleep 7001', 'm/stubborn')]}")
    for name, j in (("普通命令", normal), ("限时 15 秒的命令", timed), ("忽略终止信号、限时 30 秒的命令", stubborn)):
        t = "仍在运行"
        while "仍在运行" in t and time.time() - t0 < 60:
            t, e, sec = h.call("a", "remote_job", job_id=j)
        note(f"重连后查 {name}（断开后 {time.time() - t0:.0f} 秒）：{t[:300]!r}")
    n1 = root("wc -l < /home/dev/m/normal"); note(f"普通命令写了 {n1} 行（完整应为 41 行）")
    left = alive("m/stubborn")
    while left[0] and time.time() - t0 < 130:
        time.sleep(5); left = alive("m/stubborn")
    note(f"忽略终止信号的命令：断开后约 {time.time() - t0:.0f} 秒{'仍在运行' if left[0] else '已不在'}，写了 {root('wc -l < /home/dev/m/stubborn')} 行")
    note("logind 日志：\n" + root("journalctl -u systemd-logind -u 'session-*.scope' --since -4min --no-pager -o cat | grep -vi 'new session' | tail -12"))

    note("\n-- 2. 退出 Ora（正常关闭连接）")
    j = bg("for i in $(seq 7003); do echo $i >> ~/m/quit; sleep 1; done", timeout_sec=20); time.sleep(1)
    h.close(); time.sleep(4)
    note(f"关闭 4 秒后：{alive('m/quit')}"); time.sleep(20)
    note(f"关闭 24 秒后（已过 20 秒时限）：{alive('m/quit')}，写了 {root('wc -l < /home/dev/m/quit')} 行")

    if kill == "no": return

    note("\n-- 3. 断网一分钟再恢复（ssh 收不到断开通知）")
    h = Host("logout-net", [server("vm", ip)], [("a", "vm", "/home/dev")])
    j = job(h.call("a", "remote_exec", command="for i in $(seq 7004); do echo $i >> ~/m/net; sleep 1; done")[0])
    root_priv("ip link set eth0 down"); t0 = time.time()
    while time.time() - t0 < 60:
        time.sleep(18); note(f"断网 {time.time() - t0:.0f} 秒：{alive('m/net')}，连接状态 {h.log()[-1]['state']}")
    root_priv("ip link set eth0 up"); t1 = time.time(); seen = set()
    while time.time() - t1 < 60:
        a = alive("m/net")
        if a not in seen: seen.add(a); note(f"恢复网络 {time.time() - t1:.0f} 秒：{a}，连接状态 {h.log()[-1]['state']}")
        time.sleep(1)
    note("恢复后查：" + repr(h.call("a", "remote_job", job_id=j)[0][:200])); h.close()

    note("\n-- 4. 换成交给 systemd 的用户管理器（ADR 已否决的做法，只看边界）")
    for linger in ("没有开启 linger", "开启 linger"):
        h = Host("logout-scope", [server("vm", ip)], [("a", "vm", "/home/dev")])
        if linger == "开启 linger": note("普通账号自己开启：" + repr(h.call("a", "remote_exec", command="loginctl enable-linger; loginctl show-user dev -p Linger")[0][-120:]))
        h.call("a", "remote_exec", command="nohup systemd-run --user --scope -q sleep 7005 >/tmp/scope.log 2>&1 & sleep 1; cat /tmp/scope.log")
        a = root("pgrep -c -f '^sleep 7005|sleep 7005$'"); h.close(); time.sleep(25)
        note(f"{linger}：退出前 {a} 个进程，退出 Ora 25 秒后 {root('pgrep -fa 7005 | grep -vc pgrep')} 个")
    root("loginctl disable-linger dev; pkill -f 7005")


def root_priv(cmd):
    subprocess.run(["docker", "exec", "--privileged", "ora-gate-logind", *cmd.split()], check=True)


for k in sys.argv[1:] or ["no", "yes"]:
    run(k)
out = ROOT / f".run/logout-{'-'.join(sys.argv[1:]) or 'all'}.log"; out.write_text("\n".join(LOG) + "\n"); print("\n记录：", out)
