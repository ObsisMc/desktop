#!/usr/bin/env python3
"""自动操作一遍 Ora 界面：添加服务器 → 测试连接 → 选目录 → 聊天，并保存截图。
用法：ui-demo.py [add] [chat] [claude|codex]；不写则从启动到停止全部走一遍（Claude Code）。"""
import subprocess, sys, time
from ui import ROOT, RUN, UI, start, stop

SHOTS = RUN / "shots"
IP = subprocess.run([str(ROOT / "scripts/server-b.sh"), "ip"], capture_output=True, text=True).stdout.strip()


def add(ui):
    ui.click("选择启动模式")
    ui.shot(SHOTS / "01-入口菜单.png")
    ui.click("添加 SSH 服务器…")
    ui.type("主机", IP)
    ui.type("用户名", "dev")
    ui.click("密码")
    ui.type("css:input[type=password]", "wrong-password")
    ui.click("测试连接")
    ui.wait_text("指纹正确，继续", 40)
    ui.shot(SHOTS / "02-确认主机指纹.png")
    ui.click("指纹正确，继续")
    ui.wait_text("密码错误", 40)
    ui.shot(SHOTS / "03-密码错误.png")
    # 密码只从文件读，不出现在命令参数里。
    ui.type("css:input[type=password]", (ROOT / ".run/secrets/password").read_text().strip())
    ui.click("测试连接")
    ui.wait_text("选择目录", 40)
    ui.shot(SHOTS / "04-测试通过.png")
    ui.click("选择目录")
    ui.type("目录", "/data/app")
    ui.wait_text("orders.py")
    ui.shot(SHOTS / "05-选择目录.png")
    ui.click("保存并使用")
    ui.wait_text("server-b")
    time.sleep(1)
    ui.shot(SHOTS / "06-已选中服务器.png")


PROMPT = "tests 里有失败的测试。请找出原因，修好 orders.py，再运行测试确认。最后用一句话说明，并给出 hostname 命令的结果。"


def chat(ui, agent="claude"):
    n = "" if agent == "claude" else "codex-"
    ui.click("选择模型")
    if agent == "codex":
        ui.click("Codex")
        ui.wait_text("加载中", 40, gone=True)
        ui.click("6.1 Sol", 30)
    else:
        ui.click("Sonnet 5.5")
    time.sleep(1)
    ui.type("给 Ora 的消息", PROMPT, clear=False)
    ui.shot(SHOTS / f"{n}10-准备发送.png")
    ui.click("发送消息")
    time.sleep(6)
    ui.shot(SHOTS / f"{n}11-工作中.png")
    # 运行时发送按钮会变成停止按钮；连续两秒看不到它就算结束。
    end, quiet = time.time() + 180, 0
    while quiet < 4 and time.time() < end:
        busy = ui.js("return !!document.querySelector('[aria-label*=\"停止\"]')")
        quiet = 0 if busy else quiet + 1
        time.sleep(0.5)
    ui.shot(SHOTS / f"{n}12-完成.png")
    cards(ui, n)


def cards(ui, n):
    # 展开折叠的操作，露出读取、diff 和命令卡片。先展开分组，再展开组里的卡片。
    for _ in range(2):
        ui.js("""for (const b of document.querySelectorAll("main button[aria-expanded=false]"))
                   if (/操作|命令|读取|编辑|orders|unittest|hostname/.test(b.innerText) && !b.getAttribute("aria-haspopup")) b.click()""")
        time.sleep(0.8)
    for i, where in enumerate(["start", "center", "end"]):
        ui.js("""const m=[...document.querySelectorAll("main *")].filter(e=>e.scrollHeight>e.clientHeight+80&&/auto|scroll/.test(getComputedStyle(e).overflowY)).sort((a,b)=>b.scrollHeight-a.scrollHeight)[0];
                 if (m) m.scrollTop = {start:0, center:(m.scrollHeight-m.clientHeight)/2, end:m.scrollHeight}[arguments[0]]""", where)
        time.sleep(0.8)
        ui.shot(SHOTS / f"{n}13-展开卡片-{i + 1}.png")


def full(agent):
    """从空数据开始走完整流程并录屏；结束后关闭应用。"""
    SHOTS.mkdir(parents=True, exist_ok=True)
    start()
    rec = subprocess.Popen(["ffmpeg", "-loglevel", "error", "-y", "-f", "x11grab", "-framerate", "8", "-video_size", "1280x860", "-i", ":97",
                            "-c:v", "libx264", "-preset", "ultrafast", "-crf", "26", "-threads", "1", "-pix_fmt", "yuv420p", str(SHOTS / f"录屏-{agent}.mp4")],
                           stdin=subprocess.PIPE)
    try:
        ui = UI()
        ui.find("选择启动模式", 40)
        add(ui)
        ui.wait_text("加载中", 60, gone=True)
        chat(ui, agent)
        time.sleep(2)
    finally:
        rec.communicate(b"q", timeout=20)
        stop()
    print(f"截图和录屏在 {SHOTS}")


if __name__ == "__main__":
    steps = sys.argv[1:]
    agent = "codex" if "codex" in steps else "claude"
    if "add" in steps:
        add(UI())
    if "chat" in steps:
        chat(UI(), agent)
    if "cards" in steps:
        cards(UI(), "" if agent == "claude" else "codex-")
    if not {"add", "chat", "cards"} & set(steps):
        full(agent)
