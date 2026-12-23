#!/usr/bin/env python3
"""在虚拟机里以 root 运行（由 gates/locks.sh 启动）。逐种挂载检查 flock，再用真实执行器验证"最多执行一次"。"""
import json, os, struct, subprocess, sys, threading, time
HELPER = "/usr/local/bin/ora-gate-helper"
C2 = ["nsenter", "-t", open("/srv/c2.pid").read().strip(), "-m", "-u", "-n"]
DEV = ["setpriv", "--reuid=dev", "--regid=dev", "--clear-groups", "env", "HOME={home}", "USER=dev", "SHELL=/bin/bash"]
WORK = r'''
import fcntl, sys, time, os
mode, d = sys.argv[1], sys.argv[2]
f = open(d + "/lock", "a+")
if mode == "hold":
    fcntl.flock(f, fcntl.LOCK_EX); print("held", flush=True)
    if len(sys.argv) > 3:  # 断网后还能不能写：每秒写一次并刷盘
        g = open(d + "/owner", "a")
        while True:
            try: g.write("x"); g.flush(); os.fsync(g.fileno())
            except OSError as e: print("写入失败", e, flush=True); break
            time.sleep(1)
    time.sleep(9999)
if mode == "try":
    try: fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB); print("got")
    except BlockingIOError: print("blocked")
    except OSError as e: print("error", e)
if mode == "wait":
    t = time.time()
    while True:
        try: fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB); break
        except BlockingIOError: time.sleep(.05)
    print(f"{time.time()-t:.2f}")
if mode == "block":
    t = time.time(); fcntl.flock(f, fcntl.LOCK_EX); print(f"{time.time()-t:.1f}")
if mode == "count":  # 持锁读出、加一、写回；锁或缓存不可靠时会少数
    # NB 加重试：阻塞式加锁在 NFSv4 上由客户端逐步拉长间隔轮询，争用时会等很久（单独测）
    for _ in range(int(sys.argv[3])):
        with open(d + "/lock", "a+") as l:
            while True:
                try: fcntl.flock(l, fcntl.LOCK_EX | fcntl.LOCK_NB); break
                except BlockingIOError: time.sleep(.02)
            p = d + "/n"; n = int(open(p).read() or 0) if os.path.exists(p) else 0
            open(p, "w").write(str(n + 1))
'''
open("/srv/w.py", "w").write(WORK)


def spawn(c2, *a, home="/tmp", **k):
    return subprocess.Popen((C2 if c2 else []) + [x.format(home=home) for x in DEV] + list(a), stdout=subprocess.PIPE, text=True, **k)


def w(c2, *a):
    return spawn(c2, "python3", "/srv/w.py", *a)


def out(p, t=100):
    try: return p.communicate(timeout=t)[0].strip()
    except subprocess.TimeoutExpired:
        print(f"  {t} 秒没有结束：", p.args[-3:], subprocess.run("for p in $(pgrep -u dev); do tr '\\0' ' ' < /proc/$p/cmdline; echo; cat /proc/$p/stack; done", shell=True, capture_output=True, text=True).stdout, flush=True); raise


def kill(p):
    subprocess.run(["pkill", "-KILL", "-f", "w.py hold"]); p.wait()


class Helper:
    """直接按协议和执行器说话，不经过 SSH。"""
    def __init__(self, c2, home, epoch):
        self.p = subprocess.Popen((C2 if c2 else []) + [x.format(home=home) for x in DEV] + [HELPER, "serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.n = 0; self.hello = self.call("helper/hello", {"client": "gate", "epoch": epoch})
    def call(self, m, p):
        self.n += 1; b = json.dumps({"id": self.n, "method": m, "params": p}).encode()
        self.p.stdin.write(struct.pack(">IB", len(b), 1) + b); self.p.stdin.flush()
        h = self.p.stdout.read(5); r = json.loads(self.p.stdout.read(struct.unpack(">IB", h)[0]))
        return r.get("ok") or {"err": r["err"]}
    def close(self): self.p.stdin.close(); self.p.wait()


def once(home, rounds=20):
    """两台客户机同时收到同一个操作编号：每个编号只能执行一次。"""
    a, b = Helper(0, home, 5), Helper(1, home, 5); errs = {}
    for i in range(rounds):
        ths = [threading.Thread(target=lambda h=h: (lambda r: errs.update({r["err"]["code"] + "：" + r["err"]["message"]: 1}) if "err" in r else None)(h.call("exec/start", {"op": f"o{i}", "command": f"echo {i} >> {home}/ran-$$", "cwd": "/"}))) for h in (a, b)]
        [t.start() for t in ths]; [t.join() for t in ths]
    time.sleep(2)
    ran = subprocess.run(f"cat {home}/ran-* | sort | uniq -c | awk '{{print $1}}' | sort | uniq -c", shell=True, capture_output=True, text=True).stdout.split()
    new = Helper(1, home, 6)
    stale = a.call("exec/start", {"op": "late", "command": "true", "cwd": "/"})
    [h.close() for h in (a, b, new)]
    return {"执行次数分布（个数 次数）": ran, "出错": list(errs), "新连接接管后旧执行器再启动": stale.get("err", {}).get("code", "竟然成功")}


for d in sys.argv[1:] or ["local", "v4", "v3", "v3n", "loc", "smb", "smbn"]:
    path = f"/mnt/{d}"
    if d == "local": path = "/srv/gate"
    class R(dict):
        def __setitem__(self, k, v): super().__setitem__(k, v); print(f"  {k}：{v}", flush=True)
    r = R(); print(f"== {d}", flush=True)
    r["探测"] = {k: v for k, v in json.loads(out(spawn(0, HELPER, "probe", path)))["lock"].items() if k != "options"}
    p = w(0, "hold", path); p.stdout.readline()
    r["同机第二个进程"] = out(w(0, "try", path)); r["另一台机器"] = out(w(1, "try", path)) if d != "local" else "—"
    q = [w(0, "wait", path)] + ([w(1, "wait", path)] if d != "local" else []); time.sleep(1.5); t = time.time(); kill(p)
    done = [None] * len(q)
    ths = [threading.Thread(target=lambda i=i, x=x: (x.wait(), done.__setitem__(i, round(time.time() - t, 2)))) for i, x in enumerate(q)]
    [x.start() for x in ths]; [x.join() for x in ths]; r["持有者 kill -9 后多久拿到（秒，同机、另一台）"] = done
    p = w(0, "hold", path); p.stdout.readline(); q = w(int(d != "local"), "block", path); time.sleep(8); kill(p); t = time.time()
    out(q); r["阻塞式等锁：持有者 8 秒后退出，另一方又过多久拿到（秒）"] = round(time.time() - t, 1)
    subprocess.run(["rm", "-f", path + "/n"])
    N = 25; ps = [w(c, "count", path, str(N)) for c in ((0, 0) if d == "local" else (0, 0, 1, 1))]
    [out(x) for x in ps]; r["持锁计数"] = f"{open(path + '/n').read()}/{N * len(ps)}"
    if d != "local": r["同一编号同时到达两台"] = once(path)
