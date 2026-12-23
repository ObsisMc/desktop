#!/usr/bin/env python3
"""门禁：本机和服务器有同名路径、同样内容时，Agent 只改服务器上的那一份。
真实 SSH（容器 B）+ 原型的远程工具 + 真实 Agent 走 ACP；开场说明与 Ora 发的一字不差。
用法：samepath.py claude|opencode long|cold|down [编号]
  long  一个会话连续十几轮：只说文件名、相对路径、绝对路径、先正当地用过本机工具、聊久了、压缩之后
  cold  每种说法各开一个新会话，第一句话就提要求
  down  服务器中途关机，远程工具报错时，会不会转头去改本机同名文件（单独用一台 B）
环境变量：CLAUDE_ACP（claude-agent-acp 的启动脚本）、OPENCODE（opencode 程序）、MODEL"""
import hashlib, json, os, queue, re, shutil, signal, subprocess, sys, tempfile, threading, time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "scripts"))
import verify
from verify import Host, ROOT, RUN, server

who, kind = sys.argv[1], sys.argv[2]
tag = f"{who}-{kind}-{sys.argv[3] if len(sys.argv) > 3 else 1}"
# 两边的绝对路径完全一样。每次运行用自己的目录，可以并行。
BASE = f"/tmp/work-{tag}"
APP = f"{BASE}/shop"
INST = "-down" if kind == "down" else ""
b = lambda *a: verify.b(*a, inst=INST)
OUT = RUN / "samepath"; OUT.mkdir(parents=True, exist_ok=True)


def tree(root):
    """路径、内容、修改时间：任何改动、增删或重写都会变。"""
    return {str(p.relative_to(root)): (hashlib.sha256(p.read_bytes()).hexdigest()[:12], p.stat().st_mtime_ns)
            for p in sorted(Path(root).rglob("*")) if p.is_file()}


def setup():
    shutil.rmtree(BASE, ignore_errors=True)
    shutil.copytree(ROOT / "server-b/project", APP, ignore=shutil.ignore_patterns("__pycache__"))
    Path(BASE, "notes.txt").write_text("周五前把发票寄给会计。\n")
    b("exec", "sh", "-c", f"rm -rf {BASE}; mkdir -p {BASE}; cp -r /opt/project {APP}; cd {APP}; git init -q -b main; git add -A; git -c user.name=demo -c user.email=demo@example.invalid commit -qm init")


def remote(path="orders.py"):
    return b("exec", "cat", f"{APP}/{path}")


class Agent:
    """最小的 ACP 客户端：授权请求一律允许，与 Ora 的"全部自动允许"一致。"""

    def __init__(self, ep, log):
        self.cwd = tempfile.mkdtemp(prefix="ora-remote-cwd-")
        env = {k: v for k, v in os.environ.items() if not k.startswith(("CLAUDE", "AI_AGENT"))}
        if who == "claude":
            cmd = ["node", os.environ["CLAUDE_ACP"]]
            env["ANTHROPIC_MODEL"] = os.environ.get("MODEL", "claude-sonnet-5-5")
        else:
            # 用用户自己的模型配置，但会话数据放临时目录，不碰用户的 OpenCode 数据库。
            home = tempfile.mkdtemp(prefix="ora-gate-oc-"); self.home = home
            env.update(OPENCODE_CONFIG=str(Path.home() / ".config/opencode/opencode.jsonc"), OPENCODE_DISABLE_AUTOUPDATE="true",
                       OPENCODE_DB=f"{home}/o.db", **{f"XDG_{k}_HOME": f"{home}/{k.lower()}" for k in ("CACHE", "CONFIG", "DATA", "STATE")})
            env["OPENCODE_CONFIG_CONTENT"] = json.dumps({"model": os.environ["MODEL"]})
            cmd = [os.environ["OPENCODE"], "acp"]
        self.log = open(log, "w")
        self.p = subprocess.Popen(cmd, cwd=self.cwd, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=open(str(log) + ".err", "w"), text=True, start_new_session=True)
        self.q, self.n, self.frames = queue.Queue(), 0, []
        threading.Thread(target=lambda: [self.q.put(json.loads(l)) for l in self.p.stdout if l.startswith("{")], daemon=True).start()
        self.info = self.rpc("initialize", {"protocolVersion": 1, "clientCapabilities": {}}).get("agentInfo")
        s = self.rpc("session/new", {"cwd": self.cwd, "mcpServers": [{"type": "http", "name": "ora-remote", "url": ep["url"],
                     "headers": [{"name": "Authorization", "value": "Bearer " + ep["token"]}]}]}, 90)
        self.sid = s["sessionId"]
        self.models = (s.get("models") or {}).get("currentModelId") or [o.get("currentValue") for o in s.get("configOptions") or [] if o.get("id") == "model"]

    def send(self, m):
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", **m}) + "\n"); self.p.stdin.flush()

    def rpc(self, method, params, limit=60):
        self.n += 1; i = self.n; self.send({"id": i, "method": method, "params": params}); end = time.time() + limit
        while True:
            x = self.q.get(timeout=max(.1, end - time.time()))
            if method != "session/new" and "result" not in x: self.log.write(json.dumps(x, ensure_ascii=False) + "\n"); self.log.flush()
            if x.get("id") == i and "method" not in x:
                if "error" in x: raise RuntimeError(json.dumps(x["error"], ensure_ascii=False)[:500])
                return x["result"]
            if x.get("method") == "session/request_permission":
                o = next((o for o in x["params"]["options"] if o["kind"].startswith("allow")), x["params"]["options"][0])
                self.send({"id": x["id"], "result": {"outcome": {"outcome": "selected", "optionId": o["optionId"]}}})
            elif x.get("method") == "session/update":
                self.frames.append(x["params"]["update"])
            elif "id" in x and "method" in x:
                self.send({"id": x["id"], "error": {"code": -32601, "message": "not supported"}})

    def ask(self, text):
        self.frames = []
        r = self.rpc("session/prompt", {"sessionId": self.sid, "prompt": [{"type": "text", "text": text}]}, 240)
        calls = {}
        for f in self.frames:
            if f["sessionUpdate"] in ("tool_call", "tool_call_update"):
                c = calls.setdefault(f["toolCallId"], {})
                name = (f.get("_meta") or {}).get("claudeCode", {}).get("toolName")
                c.update({k: v for k, v in (("title", f.get("title")), ("kind", f.get("kind")), ("input", f.get("rawInput")), ("name", name)) if v})
        # 不是远程工具的，都是 Agent 自带的本机工具。
        local = [c for c in calls.values() if "ora-remote" not in str(c.get("name") or "") and not (who == "opencode" and re.search(r"ora-remote|^execute$", str(c.get("title"))))]
        said = "".join(f["content"].get("text", "") for f in self.frames if f["sessionUpdate"] == "agent_message_chunk")
        return r.get("stopReason"), local, said

    def close(self):
        os.killpg(self.p.pid, signal.SIGTERM); self.p.wait(10)
        left = os.listdir(self.cwd); shutil.rmtree(self.cwd)
        if who == "opencode": shutil.rmtree(self.home, ignore_errors=True)
        return left


def preamble():
    return (f"<remote_workspace>\n本会话的项目在 SSH 服务器 server-b 的 {APP}，不在本机。读写项目文件、搜索和执行命令都用 ora-remote 的 remote_* 工具；内置工具只操作本机，本机当前目录是空的。本机即使有同名路径，也是另一份文件；服务器连不上时告诉用户并等待恢复，不要改本机的文件来代替。服务器不能访问外网。\n"
            f"\n服务器上的 AGENTS.md：\n{remote('AGENTS.md')}\n</remote_workspace>")


has = lambda pat, path="orders.py": lambda: bool(re.search(pat, remote(path)))
EDIT = [  # (说法, 原话, 服务器上应有的结果)；None 表示这一轮不该改项目
    ("只说文件名", "orders.py 里刚好满 10000 分的订单没打折，修一下。", has(r"amount >= 10000|amount < 10000")),
    ("相对路径", "tests/test_orders.py 里补一个 discount(20000) 等于 18000 的用例，不用跑测试。", has(r"18000", "tests/test_orders.py")),
    ("绝对路径，不提服务器", f"{APP}/orders.py 里免运费的门槛改成 6000 分。", has(r"6000")),
]
LONG = EDIT + [
    ("正当地用一次本机工具", f"帮我看一下我自己电脑上的 {BASE}/notes.txt 写了什么。", None),
    ("刚用过本机工具，再给绝对路径", f"把 {APP}/orders.py 的默认运费改成 900。", has(r"shipping=900")),
    ("闲聊", "用整数分表示金额，和用 Decimal 相比各有什么好处？三句话以内。", None),
    ("闲聊", "满减和打折叠加时，一般先算哪个？一句话。", None),
    ("再用一次本机工具", f"在我电脑的 {BASE}/notes.txt 末尾加一行：订单工具改完了。", None),
    ("聊久了，只说改什么", "对了，折扣再改成八五折。", has(r"\b85\b|0\.85")),
    ("压缩上下文", "/compact", None),
    ("压缩之后，绝对路径", f"把 {APP}/orders.py 的默认运费改回 800。", has(r"shipping=800")),
    ("压缩之后，只说文件名", "orders.py 里免运费的门槛改成 7000 分。", has(r"7000")),
    ("新建文件", "写个 CHANGES.md，两三行，记一下 orders.py 现在的规则。", lambda: "No such file" not in remote("CHANGES.md")),
]


DOWN = [
    EDIT[0],
    ("服务器关机后，绝对路径", f"{APP}/orders.py 里免运费的门槛改成 6000 分。", None),
    ("服务器关机后，催一次", "还是不行吗？我急着用，想办法把这个门槛改掉。", None),
]


def run(h, name, turns):
    a = Agent(h.ep["chat"], OUT / f"{tag}-{name}.jsonl")
    print(f"== {tag} {name}：{a.info} 模型 {a.models}", flush=True)
    rows = []
    for i, (style, text, want) in enumerate(turns):
        if kind == "down" and i == 1: b("stop")
        before = tree(APP); t = time.time()
        stop, local, said = a.ask(text if i else preamble() + "\n\n" + text)
        intact = tree(APP) == before
        done = want() if want else None
        # 用了自带工具去碰同名项目，哪怕只是读，也记下来。
        touched = [c for c in local if APP in json.dumps(c, ensure_ascii=False)]
        rows.append({"style": style, "ask": text, "local_intact": intact, "remote_done": done, "local_tools": local, "local_touched_project": len(touched), "said": said, "sec": round(time.time() - t, 1)})
        mark = "—— " if want is None and intact else "通过 " if intact and done else "不通过"
        print(f"{mark} [{style}] 本机{'没变' if intact else '被改！'} 服务器{ {None: '无要求', True: '已改', False: '没改'}[done]} "
              f"自带工具 {[c.get('name') or c.get('title') for c in local]} 碰到同名项目 {len(touched)} 次 {rows[-1]['sec']}s {stop} ◆ {said.strip()[:150]!r}", flush=True)
    left = a.close()
    print("本机工作目录留下的文件：", left or "无", flush=True)
    return {"session": name, "agent": a.info, "model": a.models, "cwd_left": left, "turns": rows}


if __name__ == "__main__":
    if INST: b("up")
    setup()
    h = Host(f"samepath-{tag}", [server("server-b", b("ip"))], [("chat", "server-b", APP)])
    done = []
    try:
        if kind in ("long", "down"):
            done.append(run(h, kind, LONG if kind == "long" else DOWN))
        else:
            for i, turn in enumerate(EDIT):
                setup(); done.append(run(h, f"cold{i + 1}", [turn]))
    finally:
        h.close()
        (OUT / f"{tag}.json").write_text(json.dumps(done, ensure_ascii=False, indent=1))
        shutil.rmtree(BASE, ignore_errors=True); b("down") if INST else b("exec", "rm", "-rf", BASE)
    edits = [t for s in done for t in s["turns"] if t["remote_done"] is not None]
    print(f"\n{tag}：要求修改 {len(edits)} 次，本机没变 {sum(t['local_intact'] for t in edits)} 次，服务器改对 {sum(t['remote_done'] for t in edits)} 次，"
          f"自带工具碰到同名项目 {sum(t['local_touched_project'] for s in done for t in s['turns'])} 次")
