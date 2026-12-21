#!/usr/bin/env python3
"""让真实 Agent 在离线的 B 上"读代码、修 bug、跑测试"，再核对改动只发生在 B 上。
用法：agent-demo.py claude|codex [自定义要求]"""
import json, os, subprocess, sys, tempfile, time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from verify import Host, ROOT, RUN, b, server

who = sys.argv[1] if len(sys.argv) > 1 else "claude"
ask = sys.argv[2] if len(sys.argv) > 2 else "这个项目有一个测试没通过。找出原因，修好代码，再跑一遍测试，用一两句话告诉我结果。"
print(b("up")); print(b("reset"))
h = Host(f"agent-{who}", [server("server-b", b("ip"))], [("chat", "server-b", "/data/app")])
ep = h.ep["chat"]
# 专用空目录：不在任何仓库里，否则 Agent 会读到上层的 CLAUDE.md。
cwd = tempfile.mkdtemp(prefix="ora-remote-cwd-")
notes = b("exec", "cat", "AGENTS.md")
prompt = f"""<remote_workspace>
项目在 SSH 服务器 server-b 的 /data/app，不在本机。读写项目文件、搜索和执行命令都用 remote_* 工具；内置工具只操作本机，本机当前目录是空的。
服务器上的 AGENTS.md：
{notes}
</remote_workspace>

{ask}"""
env = {k: v for k, v in os.environ.items() if not k.startswith(("CLAUDE", "AI_AGENT"))}
if who == "claude":
    cfg = Path(h.dir / "mcp.json"); cfg.touch(0o600)
    cfg.write_text(json.dumps({"mcpServers": {"ora-remote": {"type": "http", "url": ep["url"], "headers": {"Authorization": "Bearer " + ep["token"]}}}}))
    # 与 Ora 的"全部自动允许"一致；内置工具不做限制，才能看出会不会误用。
    cmd = ["claude", "-p", "--mcp-config", str(cfg), "--strict-mcp-config", "--output-format", "stream-json", "--verbose",
           "--permission-mode", "bypassPermissions", "--model", os.environ.get("MODEL", "claude-sonnet-5-5"), "--no-session-persistence"]
else:
    env["ORA_REMOTE_TOKEN"] = ep["token"]
    cmd = ["codex", "exec", "--json", "--skip-git-repo-check", "--ephemeral", "-C", cwd,
           "-c", f'mcp_servers.ora-remote.url="{ep["url"]}"', "-c", 'mcp_servers.ora-remote.bearer_token_env_var="ORA_REMOTE_TOKEN"',
           # Ora 里 Codex 默认是 Auto review；codex exec 自己的默认值是"从不授权"，会直接拒绝写入和命令。
           *os.environ.get("CODEX_EXTRA", '-c approval_policy="on-request" -c approvals_reviewer="auto_review" -s workspace-write').split(), "-"]
t = time.time()
p = subprocess.run(cmd, input=prompt, capture_output=True, text=True, cwd=cwd, env=env, timeout=300)
out = RUN / f"agent-{who}.jsonl"; out.write_text(p.stdout)
print(f"== {who} 用时 {time.time() - t:.0f} 秒，退出码 {p.returncode}")
if p.returncode:
    print(p.stderr[-1500:])
local = 0
for line in p.stdout.splitlines():
    e = json.loads(line)
    if who == "claude":
        for c in e.get("message", {}).get("content", []) if e["type"] in ("assistant", "user") else []:
            if not isinstance(c, dict): continue
            if c["type"] == "tool_use":
                local += not c["name"].startswith("mcp__ora-remote__")
                print("→", c["name"], json.dumps(c["input"], ensure_ascii=False)[:300])
            elif c["type"] == "tool_result":
                r = c["content"] if isinstance(c["content"], str) else "".join(x.get("text", "") for x in c["content"])
                print("  ←", r[:400].replace("\n", "\n    "))
            elif c["type"] == "text":
                print("◆", c["text"])
        if e["type"] == "result":
            print(f"（{e['num_turns']} 轮）")
    elif e["type"] == "item.completed":
        i = e["item"]
        if i["type"] == "mcp_tool_call":
            r = "".join(x.get("text", "") for x in (i.get("result") or {}).get("content", []))
            print("→", i["server"], i["tool"], json.dumps(i["arguments"], ensure_ascii=False)[:300]); print("  ←", (r or str(i.get("error")))[:400].replace("\n", "\n    "))
        elif i["type"] in ("command_execution", "file_change"):
            local += 1; print("→ 本机工具", json.dumps(i, ensure_ascii=False)[:300])
        elif i["type"] == "agent_message":
            print("◆", i["text"])
print("\n== 核对"); print("误用本机工具次数：", local)
print("本机工作目录内容：", os.listdir(cwd) or "空")
print("B 上的改动：\n" + b("exec", "git", "diff"))
print("B 上的测试：", b("exec", "python3", "-m", "unittest", "discover", "-s", "tests").splitlines()[-1])
calls = [l for l in h.log("mcp.log") if l["event"] == "mcp" and l["method"] == "tools/call"]
print("客户端：", {l["agent"] for l in h.log("mcp.log") if l["event"] == "mcp"})
print("每次调用带的 _meta：", json.dumps([c["meta"] for c in calls[:2]], ensure_ascii=False)[:900])
h.close(); os.rmdir(cwd) if not os.listdir(cwd) else None
