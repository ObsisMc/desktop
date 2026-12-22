#!/usr/bin/env python3
"""核心链路自动验证：直接用 HTTP MCP 调七个工具，不经过 Agent。
用法：verify.py [login|files|jobs|long|outage|silent]...   不写就并行跑全部（约 1 分钟）。outage、silent 各用单独一台 B。"""
import json, os, re, signal, subprocess, sys, threading, time, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RUN = ROOT / ".run"
ARCH = os.uname().machine


def b(*args, inst=""):
    r = subprocess.run([str(ROOT / "scripts/server-b.sh"), *args], capture_output=True, text=True, env={**os.environ, "INSTANCE": inst})
    return (r.stdout + r.stderr).strip()


def server(sid, ip, auth="key", user="dev", port=22, secret=None, key=None):
    s = {"id": sid, "name": sid, "host": ip, "port": port, "user": user, "trust_first": True}
    if auth == "key":
        s["auth"] = {"key": {"path": str(key or RUN / "secrets/id_ed25519")}}
    else:
        s["auth"] = "password"
        s["password_file"] = str(secret or RUN / "secrets/password")
    return s


class Host:
    """一个独立的本机端进程，数据目录互不相干。"""

    def __init__(self, name, servers, sessions, askpass=ROOT / "target/host/debug/ora-askpass"):
        self.dir = RUN / "verify" / name
        subprocess.run(["rm", "-rf", str(self.dir)])
        self.dir.mkdir(parents=True, mode=0o700)
        cfg = {"data_dir": str(self.dir), "askpass": str(askpass),
               "helpers": {ARCH: str(ROOT / f"target/{ARCH}-unknown-linux-musl/release/ora-remote-helper")},
               "servers": servers, "endpoints": str(self.dir / "endpoints.json"),
               "sessions": [{"key": k, "server": s, "root": r} for k, s, r in sessions]}
        (self.dir / "config.json").write_text(json.dumps(cfg))
        assert all(s["host"] for s in servers), "没有拿到 B 的地址"
        self.p = subprocess.Popen([str(ROOT / "target/host/debug/ora-ssh-demo"), str(self.dir / "config.json")], stdout=subprocess.PIPE, text=True)
        self.out = []
        for line in self.p.stdout:
            if line.strip() == "就绪":
                break
            self.out.append(line.strip())
        self.ep = json.loads((self.dir / "endpoints.json").read_text())

    def log(self, name="host.log"):
        f = self.dir / name
        return [json.loads(l) for l in f.read_text().splitlines()] if f.exists() else []

    def ssh_pid(self):
        return [l["ssh_pid"] for l in self.log() if l["state"] == "ready"][-1]

    def call(self, session, tool, call_id=None, **args):
        ep = self.ep[session]
        params = {"name": tool, "arguments": args}
        if call_id:
            params["_meta"] = {"claudecode/toolUseId": call_id}
        body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params}).encode()
        req = urllib.request.Request(ep["url"], body, {"Authorization": "Bearer " + ep["token"], "Content-Type": "application/json"})
        t = time.time()
        r = json.load(urllib.request.urlopen(req, timeout=60))["result"]
        return r["content"][0]["text"], r["isError"], time.time() - t

    def close(self):
        self.p.send_signal(signal.SIGINT)
        self.p.wait(5)


results = []


def check(group, name, ok, evidence=""):
    results.append(ok)
    ev = str(evidence).replace("\n", " ⏎ ")
    print(f"{'通过  ' if ok else '不通过'} [{group}] {name}" + (f" —— {ev[:230]}" if ev else ""), flush=True)


def job(text):
    return re.search(r"任务编号：(\w+)", text).group(1)


def login():
    g, ip = "登录", b("ip")
    for t in ("https://1.1.1.1", "https://api.anthropic.com"):
        out = b("exec", "curl", "-sS", "-m", "4", t)
        check(g, f"B 访问不了 {t}", "curl:" in out, out)
    bad = RUN / "verify-bad-password"
    bad.write_text("wrong")
    badkey = RUN / "verify-bad-key"
    if not badkey.exists():
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(badkey)])
    # 带口令的私钥：口令同样只经 askpass 传递。
    phrase, locked = RUN / "verify-passphrase", RUN / "verify-locked-key"
    phrase.write_text("proto phrase")
    if not locked.exists():
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "proto phrase", "-f", str(locked)])
    b("exec", "sh", "-c", f"grep -qF '{locked.with_suffix('.pub').read_text().split()[1]}' ~/.ssh/authorized_keys || echo '{locked.with_suffix('.pub').read_text().strip()}' >> ~/.ssh/authorized_keys")
    lk = server("lockedkey", ip, key=locked); lk["password_file"] = str(phrase)
    before = b("logs")
    h = Host("login", [lk, server("k", ip), server("p", ip, "password", user="ops"),
                       server("badpw", ip, "password", user="ops", secret=bad), server("badkey", ip, key=badkey),
                       server("badport", ip, port=2222), server("badhost", "no-such-host.invalid")],
             [("a", "k", "/data/app"), ("b", "k", "/data/app"), ("c", "p", "/tmp")])
    new = b("logs")[len(before):]
    for line in h.out:
        sid = line.split("：")[0]
        want = {"lockedkey": "已连接", "k": "已连接", "p": "已连接", "badpw": "密码错误", "badkey": "不接受", "badport": "拒绝连接", "badhost": "无法解析"}[sid]
        check(g, {"lockedkey": "带口令的密钥登录", "k": "密钥登录", "p": "密码登录", "badpw": "错误密码有明确提示", "badkey": "错误密钥有明确提示", "badport": "端口不通有明确提示", "badhost": "主机名错误有明确提示"}[sid], want in line, line)
    ports = {}
    for s in "abc":
        out, err, _ = h.call(s, "remote_exec", command="echo user=$(whoami) port=$(echo $SSH_CONNECTION | cut -d' ' -f2)")
        ports[s] = out.split("port=")[-1].strip()
        check(g, f"会话 {s} 能执行命令，输出不含 .bashrc 杂音", not err and "欢迎登录" not in out, out)
    new = b("logs")[len(before):]
    n = new.count(f"port {ports['a']} ssh2: ED25519")
    check(g, "会话 a、b 共用一次登录", ports["a"] == ports["b"] and n == 1, f"两个会话的 SSH 来源端口都是 {ports['a']}，sshd 对这个端口只记录了 {n} 次 Accepted publickey")
    check(g, "sshd 确认另一台用的是密码", f"Accepted password for ops from" in new and f"port {ports['c']} ssh2" in new)
    noask = Host("noaskpass", [server("n", ip)], [], askpass="/没有/ora-askpass")
    check(g, "应答程序启动不了时说明真正的原因", "启动不了密码应答程序" in noask.out[0], noask.out[0])
    noask.close()
    pw = (RUN / "secrets/password").read_text()
    leaked = [str(f) for f in h.dir.iterdir() if f.is_file() and pw in f.read_text(errors="ignore")]
    cmd = b"".join(Path(f"/proc/{p}/{f}").read_bytes() for p in [h.p.pid, *[l["ssh_pid"] for l in h.log() if l["state"] == "ready"]] for f in ("cmdline", "environ"))
    check(g, "密码不在日志、命令参数和环境变量里", not leaked and pw.encode() not in cmd)
    h.close()


def files():
    g, ip = "文件", b("ip")
    h = Host("files", [server("f", ip)], [("a", "f", "/tmp/vf"), ("b", "f", "/tmp/vf")])
    b("exec", "sh", "-c", "rm -rf /tmp/vf; mkdir /tmp/vf; printf 'one\\ntwo\\ntwo\\n' > /tmp/vf/x.txt; chmod 750 /tmp/vf/x.txt")
    t, e, _ = h.call("a", "remote_edit", path="x.txt", old_text="one", new_text="1")
    check(g, "没读过不能改", e and "remote_not_read" in t, t)
    t, e, _ = h.call("a", "remote_read", path="x.txt")
    check(g, "读取", not e and "one" in t, t)
    t, e, _ = h.call("a", "remote_edit", path="x.txt", old_text="two", new_text="2")
    check(g, "不唯一时拒绝", e and "not_unique" in t, t)
    t, e, _ = h.call("a", "remote_edit", path="x.txt", old_text="one", new_text="1")
    check(g, "修改成功且保留权限", not e and b("exec", "stat", "-c", "%a", "/tmp/vf/x.txt") == "750", t)
    b("exec", "sh", "-c", "echo other >> /tmp/vf/x.txt")
    t, e, _ = h.call("a", "remote_edit", path="x.txt", old_text="1", new_text="一")
    check(g, "别人改过后拒绝覆盖", e and "file_changed" in t, t)
    t, e, _ = h.call("b", "remote_write", path="x.txt", content="z")
    check(g, "另一个会话没读过，不能覆盖", e and "not_read" in t, t)
    t, e, _ = h.call("a", "remote_write", path="sub/new.py", content="import os\n")
    check(g, "新建文件", not e and b("exec", "stat", "-c", "%a", "/tmp/vf/sub/new.py") == "644", t)
    t, e, _ = h.call("a", "remote_search", mode="content", pattern=r"^import\s")
    check(g, "按内容搜索", "sub/new.py:1:" in t, t)
    t, e, _ = h.call("a", "remote_search", mode="files", pattern="*.txt")
    check(g, "按文件名搜索", "x.txt" in t, t)
    t, e, _ = h.call("a", "remote_exec", command="echo out; echo err >&2; exit 7")
    check(g, "非零退出码不算工具失败", not e and "退出码 7" in t and "err" in t, t)
    h.close()


def jobs():
    g, ip = "命令", b("ip")
    h = Host("jobs", [server("j", ip)], [("a", "j", "/tmp")])
    b("exec", "sh", "-c", "rm -f /tmp/vcount /tmp/vcount2")
    # 强制断开：命令运行中杀掉 ssh。
    cmd = "echo ran >> /tmp/vcount; sleep 6; echo finished; exit 3"
    got = {}
    th = threading.Thread(target=lambda: got.update(r=h.call("a", "remote_exec", "cut-1", command=cmd)))
    th.start(); time.sleep(1.5)
    old = h.ssh_pid(); os.kill(old, signal.SIGKILL); time.sleep(0.5)
    during = b("exec", "sh", "-c", "ps -eo args | grep -c '[s]leep 6'")
    th.join()
    t, e, sec = got["r"]
    check(g, "断线期间命令仍在 B 上运行", during != "0", f"断线后看到 {during} 个进程")
    check(g, "重连后拿到同一次执行的结果", "退出码 3" in t and "finished" in t, f"{sec:.1f} 秒，{t}")
    check(g, "没有重复执行", b("exec", "cat", "/tmp/vcount") == "ran", f"ssh {old} → {h.ssh_pid()}")
    t2, _, _ = h.call("a", "remote_exec", "cut-1", command=cmd)
    check(g, "同一调用编号重复到达时不再执行", "退出码 3" in t2 and b("exec", "cat", "/tmp/vcount") == "ran")
    # 断线瞬间发出的命令：要么执行一次，要么明确说没执行。
    os.kill(h.ssh_pid(), signal.SIGKILL)
    t, e, _ = h.call("a", "remote_exec", "cut-2", command="echo ran >> /tmp/vcount2")
    n = b("exec", "sh", "-c", "cat /tmp/vcount2 2>/dev/null | wc -l")
    check(g, "断线瞬间发出的命令结果与事实一致", (not e and n == "1") or (e and "没有执行" in t and n == "0"), f"执行 {n} 次，{t}")
    t, _, _ = h.call("a", "remote_exec", command="nohup sleep 301 >/dev/null 2>&1 & echo started")
    j = re.search(r"remote_stop (\w+)", t)
    check(g, "命令留下的后台进程看得见", bool(j), t)
    t, _, _ = h.call("a", "remote_stop", job_id=j.group(1))
    check(g, "并且停得掉", b("exec", "sh", "-c", "ps -eo args | grep -c '[s]leep 301'").startswith("0"), t)
    t, _, _ = h.call("a", "remote_exec", command="sleep 302", timeout_sec=1)
    check(g, "超时由监护进程终止", "超时，已终止" in t, t)
    h.close(); time.sleep(1)
    left = b("exec", "sh", "-c", "ps -eo pid,args | grep -E 'supervise .*-j/|[s]leep (6|301|302)' | grep -v grep")
    check(g, "结束后没有残留进程", left == "", left)


def long():
    g, ip = "长命令", b("ip")
    h = Host("long", [server("l", ip)], [("a", "l", "/tmp")])
    t, e, sec = h.call("a", "remote_exec", command="echo begin; sleep 50; echo end; exit 5")
    check(g, "50 秒的命令在 45 秒时返回任务编号", 44 < sec < 47 and "任务编号" in t, f"{sec:.1f} 秒，{t}")
    after = re.search(r"after=(\S+)", t).group(1)
    t, e, sec = h.call("a", "remote_job", job_id=job(t), after=after)
    check(g, "remote_job 拿到退出码和新输出", "退出码 5" in t and "end" in t and "begin" not in t, f"{sec:.1f} 秒，{t}")
    h.close()


def outage():
    g, inst = "连不上", "-net"
    b("up", inst=inst); ip = b("ip", inst=inst)
    h = Host("outage", [server("o", ip)], [("a", "o", "/tmp"), ("b", "o", "/tmp")])
    proof = Path("/tmp/ora-proto-should-not-exist"); proof.unlink(missing_ok=True)
    h.call("a", "remote_exec", command="true")
    b("stop", inst=inst)
    out = {}
    def go(name, tool, **a):
        out[name] = h.call(name, tool, **a)
    ths = [threading.Thread(target=go, args=("a", "remote_exec"), kwargs={"command": f"touch {proof}"}),
           threading.Thread(target=go, args=("b", "remote_read"), kwargs={"path": "/etc/hostname"})]
    [x.start() for x in ths]; [x.join() for x in ths]
    t, e, sec = out["a"]
    check(g, "B 关机后命令明确报错", e and "remote_unavailable" in t and "没有执行" in t, f"{sec:.1f} 秒，{t}")
    check(g, "没有在本机执行", not proof.exists())
    t, e, _ = out["b"]
    check(g, "读取也报错，不返回空内容", e and "remote_unavailable" in t, t)
    b("up", inst=inst)
    t, e, sec = h.call("a", "remote_exec", command="hostname")
    check(g, "B 恢复后自动重连", not e and "server-b" in t, f"{sec:.1f} 秒，{t}")
    h.close(); b("down", inst=inst)


def silent():
    g, inst = "静默断网", "-cut"
    b("up", inst=inst)
    h = Host("silent", [server("s", b("ip", inst=inst))], [("a", "s", "/tmp")])
    got = {}
    th = threading.Thread(target=lambda: got.update(r=h.call("a", "remote_exec", command="echo ran >> /tmp/n; sleep 20; echo finished; exit 4")))
    th.start(); time.sleep(1.5)
    b("cut", inst=inst); t0 = time.time()
    while h.log()[-1]["state"] == "ready" and time.time() - t0 < 50:
        time.sleep(0.2)
    check(g, "没有断开通知时靠心跳发现", h.log()[-1]["state"] != "ready", f"{time.time() - t0:.0f} 秒后发现")
    b("uncut", inst=inst); th.join()
    t, e, sec = got["r"]
    if "退出码" not in t:
        t, e, _ = h.call("a", "remote_job", job_id=job(t))
    n = b("exec", "cat", "/tmp/n", inst=inst)
    check(g, "恢复后拿到同一次执行的结果，只执行一次", "退出码 4" in t and "finished" in t and n == "ran", f"首次调用 {sec:.1f} 秒返回，{t}")
    h.close(); b("down", inst=inst)


GROUPS = {f.__name__: f for f in (login, files, jobs, long, outage, silent)}
if __name__ == "__main__":
    print(b("up"))
    def guarded(f):
        try:
            f()
        except Exception as e:
            check(f.__name__, "脚本出错", False, repr(e))
    ths = [threading.Thread(target=guarded, args=(GROUPS[n],)) for n in (sys.argv[1:] or GROUPS)]
    [t.start() for t in ths]; [t.join() for t in ths]
    print(f"\n{sum(results)}/{len(results)} 项通过")
    sys.exit(not all(results))
