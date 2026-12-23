#!/usr/bin/env python3
"""通过 WebDriver 操作 desktop 窗口（虚拟显示器 :97）。
用法：ui.py start | stop | shot 文件 | click 文字 | type 标签或css 内容 | js 代码 | text"""
import http.client, json, os, signal, subprocess, sys, time, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RUN = ROOT / ".run/desktop"
STATE = RUN / "ui.json"
W = str(Path(__file__).resolve().parents[3])
DRIVER = "http://127.0.0.1:4555"
SIZE = (1280, 860)


def call(method, path, body=None, timeout=25):
    req = urllib.request.Request(DRIVER + path, json.dumps(body).encode() if body is not None else None, {"Content-Type": "application/json"}, method=method)
    for attempt in range(3):
        try:
            return json.load(urllib.request.urlopen(req, timeout=timeout))["value"]
        except urllib.error.HTTPError as e:
            raise RuntimeError(e.read().decode()[:600]) from None
        except http.client.RemoteDisconnected:
            # tauri-driver 偶尔拿一条已被 WebKitWebDriver 关掉的旧连接转发，请求没有送达，重发即可。
            if attempt == 2:
                raise
            time.sleep(0.2)


def wait_port(port, seconds=40):
    import socket
    end = time.time() + seconds
    while time.time() < end:
        with socket.socket() as s:
            if s.connect_ex(("127.0.0.1", port)) == 0:
                return
        time.sleep(0.3)
    raise SystemExit(f"端口 {port} 没有就绪")


class UI:
    def __init__(self):
        self.sid = json.loads(STATE.read_text())["sid"]

    def cmd(self, method, path, body=None):
        return call(method, f"/session/{self.sid}{path}", body)

    def js(self, code, *args):
        return self.cmd("POST", "/execute/sync", {"script": code, "args": list(args)})

    def find(self, what, timeout=15):
        """按 css（以 css: 开头）、无障碍名称或可见文字找元素，文字优先取最内层、最后出现的。"""
        if what.startswith("css:"):
            q = {"using": "css selector", "value": what[4:]}
        else:
            t = json.dumps(what, ensure_ascii=False)
            q = {"using": "xpath", "value": f"(//*[@aria-label={t} or @placeholder={t} or @id=//label[normalize-space()={t}]/@for or normalize-space(text())={t} or (normalize-space(.)={t} and (self::button or @role='menuitem' or @role='option'))][not(self::label) and not(self::title)])[last()]"}
        end = time.time() + timeout
        while True:
            for e in self.cmd("POST", "/elements", q):
                eid = next(iter(e.values()))
                if self.cmd("GET", f"/element/{eid}/displayed"):
                    return eid
            if time.time() > end:
                raise RuntimeError(f"找不到：{what}")
            time.sleep(0.2)

    def click(self, what, timeout=15):
        end = time.time() + timeout
        while True:
            try:
                self.cmd("POST", f"/element/{self.find(what, timeout)}/click", {})
                break
            except RuntimeError as e:
                # 弹窗动画期间会被遮挡，点击没有发生，等一下再点。
                if "intercepted" not in str(e) or time.time() > end:
                    raise
                time.sleep(0.3)
        time.sleep(0.4)

    def type(self, what, text, clear=True):
        eid = self.find(what)
        if clear:
            self.cmd("POST", f"/element/{eid}/clear", {})
        self.cmd("POST", f"/element/{eid}/value", {"text": text})

    def text(self):
        return self.js("return document.body.innerText")

    def wait_text(self, needle, timeout=60, gone=False):
        end = time.time() + timeout
        while (needle in self.text()) == gone:
            if time.time() > end:
                raise RuntimeError(f"等不到：{needle}")
            time.sleep(0.4)

    def shot(self, path):
        Path(path).parent.mkdir(parents=True, exist_ok=True)
        # 不用 WebDriver 的截图：窗口静止时 WebKit 会一直不返回。直接截虚拟屏幕。
        subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "x11grab", "-video_size", f"{SIZE[0]}x{SIZE[1]}",
                        "-i", ":97", "-frames:v", "1", "-update", "1", str(path)], check=True, timeout=20)


def start():
    env = {k: v for k, v in os.environ.items() if not k.startswith(("CLAUDE", "AI_AGENT"))}
    env |= {"DISPLAY": ":97", "GDK_BACKEND": "x11", "WEBKIT_DISABLE_COMPOSITING_MODE": "1", "LANG": "zh_CN.UTF-8"}
    pids = []
    def bg(name, cmd, **kw):
        log = open(RUN / f"{name}.log", "w")
        pids.append(subprocess.Popen(cmd, stdout=log, stderr=log, stdin=subprocess.DEVNULL, start_new_session=True, env=env, **kw).pid)
    bg("xvfb", ["Xvfb", ":97", "-screen", "0", f"{SIZE[0]}x{SIZE[1]}x24", "-nolisten", "tcp"])
    bg("vite", ["deno", "task", "dev"], cwd=f"{W}/apps/desktop")
    wait_port(1420)
    bg("driver", ["tauri-driver", "--port", "4555", "--native-port", "4556"])
    wait_port(4555)
    STATE.write_text(json.dumps({"pids": pids}))
    v = call("POST", "/session", {"capabilities": {"alwaysMatch": {"tauri:options": {"application": str(ROOT / "scripts/desktop-app.sh")}}}}, 90)
    STATE.write_text(json.dumps({"pids": pids, "sid": v["sessionId"]}))
    ui = UI()
    ui.cmd("POST", "/window/rect", {"x": 0, "y": 0, "width": SIZE[0], "height": SIZE[1]})
    print("已启动", v["sessionId"])


def stop():
    s = json.loads(STATE.read_text())
    if "sid" in s:
        try:
            call("DELETE", f"/session/{s['sid']}", timeout=15)
        except Exception as e:
            print("关闭窗口：", e)
    # 只结束自己启动的进程组。
    for pid in reversed(s["pids"]):
        try:
            os.killpg(pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
    STATE.unlink()
    print("已停止")


if __name__ == "__main__":
    c, a = sys.argv[1], sys.argv[2:]
    if c == "start": start()
    elif c == "stop": stop()
    else:
        ui = UI()
        r = {"shot": ui.shot, "click": ui.click, "type": ui.type, "js": ui.js, "text": ui.text}[c](*a)
        if r is not None:
            print(r if isinstance(r, str) else json.dumps(r, ensure_ascii=False, indent=1))
