#!/usr/bin/env python3
"""在任何电脑上检查本机的 ssh 能不能用：真实登录一台 Linux 服务器，再跑命令、改文件、中途断开。
只需要 Python 3.9+ 和先运行过 build.ts。会在服务器的 /tmp 里建一个目录，结束时删除。
  python smoke.py --host 1.2.3.4 --user me --key C:/Users/me/.ssh/id_ed25519
  python smoke.py --host 1.2.3.4 --user me --password        （运行后输入，不进命令行）
加 --passphrase 表示密钥带口令。密码也可以用 --secret-file 从文件读。"""
import argparse, getpass, json, os, re, shutil, subprocess, sys, tempfile, threading, time, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXE = ".exe" if os.name == "nt" else ""
sys.stdout.reconfigure(encoding="utf-8")

a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
a.add_argument("--host", required=True)
a.add_argument("--port", type=int, default=22)
a.add_argument("--user", required=True)
a.add_argument("--key")
a.add_argument("--password", action="store_true")
a.add_argument("--passphrase", action="store_true")
a.add_argument("--secret-file")
a.add_argument("--expect-fail", help="只检查登录失败，并且提示里有这段文字")
a = a.parse_args()

# 目录故意带空格和中文，正好检查 Windows 用户名常见的情况。
work = Path(tempfile.mkdtemp(prefix="ora 测试 "))
failed = []


def check(name, ok, evidence=""):
    print(("通过   " if ok else "不通过 ") + name + (f" —— {str(evidence).strip()[:300]!r}" if evidence else ""), flush=True)
    if not ok:
        failed.append(name)


def ssh_pids():
    log = work / "data" / "host.log"
    return [json.loads(l)["ssh_pid"] for l in log.read_text("utf-8").splitlines() if '"ready"' in l]


demo = None
try:
    askpass = work / f"ora-askpass{EXE}"
    shutil.copy(ROOT / "dist" / askpass.name, askpass)
    server = {"id": "s", "name": "s", "host": a.host, "port": a.port, "user": a.user, "trust_first": True,
              "auth": "password" if a.password else {"key": {"path": a.key}}}
    if a.secret_file:
        server["password_file"] = a.secret_file
    elif a.password or a.passphrase:
        secret = work / "secret"
        secret.touch(mode=0o600)
        secret.write_text(getpass.getpass("密码或密钥口令："), "utf-8")
        server["password_file"] = str(secret)
    remote = f"/tmp/ora-smoke-{os.getpid()}-{int(time.time())}"
    config = {"data_dir": str(work / "data"), "askpass": str(askpass), "endpoints": str(work / "endpoints.json"),
              "helpers": {x: str(ROOT / "dist" / f"ora-remote-helper-{x}") for x in ("x86_64", "aarch64")},
              "servers": [server], "sessions": [{"key": "t", "server": "s", "root": "/tmp"}]}
    (work / "config.json").write_text(json.dumps(config), "utf-8")
    demo = subprocess.Popen([str(ROOT / "target/host/debug" / f"ora-ssh-demo{EXE}"), str(work / "config.json")],
                            stdout=subprocess.PIPE, text=True, encoding="utf-8")
    line = demo.stdout.readline().strip()
    if a.expect_fail:
        check(f"登录失败时提示“{a.expect_fail}”", a.expect_fail in line, line)
        sys.exit(bool(failed))
    check("登录并装好执行器", "已连接" in line, line)
    if failed:
        sys.exit(1)
    while demo.stdout.readline().strip() != "就绪":
        assert demo.poll() is None, "ora-ssh-demo 意外退出"
    ep = json.loads((work / "endpoints.json").read_text("utf-8"))["t"]

    def call(tool, **args):
        body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}}).encode()
        req = urllib.request.Request(ep["url"], body, {"Authorization": "Bearer " + ep["token"], "Content-Type": "application/json"})
        r = json.load(urllib.request.urlopen(req, timeout=90))["result"]
        return r["content"][0]["text"], r["isError"]

    text, bad = call("remote_exec", command=f"mkdir {remote} && uname -sm && whoami")
    check("在服务器上执行命令", not bad and "Linux" in text and a.user in text, text)
    call("remote_write", path=f"{remote}/a.txt", content="第一行\nold\n")
    call("remote_read", path=f"{remote}/a.txt")
    text, bad = call("remote_edit", path=f"{remote}/a.txt", old_text="old", new_text="new")
    check("修改服务器上的文件", not bad, text)
    text, _ = call("remote_exec", command=f"cat {remote}/a.txt")
    check("中文和换行没有变化", "第一行\nnew" in text and "\r" not in text, text)

    # 命令运行中强制结束 ssh，应当自动重连并拿到同一次结果。
    box = {}
    t = threading.Thread(target=lambda: box.update(r=call("remote_exec", command=f"echo run >> {remote}/count; sleep 12; echo finished; exit 7")))
    t.start()
    time.sleep(4)
    pid = str(ssh_pids()[-1])
    subprocess.run(["taskkill", "/F", "/PID", pid] if EXE else ["kill", "-9", pid], check=True, stdout=subprocess.DEVNULL)
    t.join()
    check("断开后拿到原命令的结果", "finished" in box["r"][0] and "7" in box["r"][0], box["r"][0])
    text, _ = call("remote_exec", command=f"grep -c run {remote}/count; rm -rf {remote}")
    check("命令只执行了一次", re.search(r"^1$", text, re.M) is not None, text)

    # 强制结束本机程序，ssh 应当跟着退出。
    pid = str(ssh_pids()[-1])
    demo.kill()
    demo.wait()
    time.sleep(3)
    if EXE:
        alive = pid in subprocess.run(["tasklist", "/FI", f"PID eq {pid}", "/NH"], capture_output=True, text=True, errors="replace").stdout
    else:
        alive = Path(f"/proc/{pid}/cmdline").exists()
    check("程序退出后没有残留 ssh", not alive)
finally:
    if demo and demo.poll() is None:
        demo.kill()
        demo.wait()
    shutil.rmtree(work, ignore_errors=True)
print("全部通过" if not failed else f"{len(failed)} 项不通过")
sys.exit(bool(failed))
