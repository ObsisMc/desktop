#!/usr/bin/env python3
"""在虚拟机里以 root 运行：持锁的客户机断网、NFS 服务端停止时，锁会怎样。用法：locks-faults.py [cut-v4] [cut-v3] [server]"""
import subprocess, sys, threading, time
sys.argv, todo = ["x", "none"], sys.argv[1:] or ["cut-v4", "cut-v3", "server"]
src = open("/w/locks-in-vm.py").read().split("\nfor d in sys.argv")[0]
exec(src)


def sh(c): return subprocess.run(c, shell=True, capture_output=True, text=True).stdout.strip()


def cut(d, limit):
    path = f"/mnt/{d}"; subprocess.run(["rm", "-f", path + "/owner"])
    p = w(1, "hold", path, "write"); p.stdout.readline(); time.sleep(2)
    said = []; threading.Thread(target=lambda: [said.append((round(time.time() - t, 1), l.strip())) for l in p.stdout], daemon=True).start()
    t = time.time(); sh("ip netns exec c2 ip link set v2 down")
    q = w(0, "wait", path)
    try: q.communicate(timeout=limit); got = round(time.time() - t, 1)
    except subprocess.TimeoutExpired: q.kill(); got = None
    n = len(open(path + "/owner").read())
    sh("ip netns exec c2 ip link set v2 up"); back = time.time() - t; time.sleep(25)
    after = len(open(path + "/owner").read())
    print(f"== {d} 持有者所在机器断网：另一台 {'%.1f 秒后拿到锁' % got if got else f'{limit} 秒内一直拿不到'}")
    print(f"  {back:.0f} 秒时恢复网络，之后旧持有者又写成功 {after - n} 次；它看到：{said or '没有任何错误'}", flush=True)
    kill(p)


if "cut-v4" in todo: cut("v4", 200)
if "cut-v3" in todo: cut("v3", 150)
if "server" in todo:
    h = Helper(0, "/mnt/soft", 7); print("== NFS 服务端停止（soft 挂载）\n  停止前握手：", h.hello)
    sh("rpc.nfsd 0"); t = time.time()
    print("  直接加锁：", out(w(0, "try", "/mnt/soft")), f"（{time.time() - t:.0f} 秒）"); t = time.time()
    print("  执行器收到启动命令：", h.call("exec/start", {"op": "down1", "command": "echo ran > /tmp/ran-down1", "cwd": "/"}), f"（{time.time() - t:.0f} 秒）")
    sh("rpc.nfsd 4"); t = time.time()
    print("  服务端恢复后加锁：", out(w(0, "wait", "/mnt/soft")), "秒后拿到"); print("  命令实际执行：", "是" if sh("cat /tmp/ran-down1") else "否")
    print("  同一编号再发一次：", h.call("exec/start", {"op": "down1", "command": "echo ran > /tmp/ran-down1", "cwd": "/"}).keys()); h.close()
