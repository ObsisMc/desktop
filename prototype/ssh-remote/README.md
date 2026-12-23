# SSH 远程项目原型

Agent 和模型调用留在本机（A），读写文件和执行命令发生在服务器（B）。B 不能联网，也没有安装 Agent。
这是验证设计用的临时代码，不合入产品仓库。验证结果和要改的设计见 [结论.md](结论.md)。

**在 Windows 或其他电脑上测试，看 [在其他电脑上测试.md](在其他电脑上测试.md)。** 下面是在 Linux 上用 Docker 演示的方法。

## 一条命令看效果

```bash
./demo.sh
```

它会编译、启动离线的测试服务器 B，再让真实的 Claude Code 在 B 上读代码、修 bug、跑测试，最后核对改动只在 B 上。
会用到你本机已登录的 Claude 额度（一次约 6 轮、几十秒）。

| 命令                              | 作用                                                                                    |
| --------------------------------- | --------------------------------------------------------------------------------------- |
| `./demo.sh` 或 `./demo.sh claude` | 用 Claude Code 演示                                                                     |
| `./demo.sh codex`                 | 用 Codex 演示                                                                           |
| `./demo.sh verify`                | 不用 Agent，自动验证登录、断线、长命令等，约 1 分钟                                     |
| `./demo.sh ui`                    | 启动带远程功能的 Ora 界面（需要能显示窗口的环境）                                       |
| `./demo.sh ui-record`             | 在虚拟显示器里自动操作一遍 Ora 界面，保存截图和录屏（约 1 分半）；加 `codex` 换成 Codex |
| `./demo.sh stop`                  | 停掉并删除测试服务器 B 和它的网络                                                       |

`ui-record` 需要先编译过 desktop（跑一次 `./demo.sh ui`，首次约 10 分钟），以及 `Xvfb`、`ffmpeg`、`tauri-driver`、`WebKitWebDriver`；结果在 `.run/desktop/shots/`。

首次运行前需要：Docker、Deno、Rust 1.95、已登录的 `claude` 或 `codex`。`ui` 和 `ui-record` 还需要两个插件包，用环境变量 `CLAUDE_ORAX`、`CODEX_ORAX` 指定位置。

## 停止和清理

- `./demo.sh stop` 删除容器 `ora-ssh-proto-b` 和网络 `ora-ssh-proto-net`。
- `./demo.sh ui` 关闭窗口就停止；`ui-record` 会自己停止，中途打断时用 `./scripts/ui.py stop`。
- 镜像用 `docker rmi ora-ssh-proto-b` 删除。
- 测试密钥、密码、日志和界面数据都在 `.run/`（不进 Git），可以整个删掉。
- 没有改动 `~/.ssh`、本机 sshd 和真实的 `~/.ora`。

## 在 Ora 界面里手动试

`./demo.sh ui` 之后，点聊天框上方的"本机"按钮 →"添加 SSH 服务器…"：

| 字段     | 填写                                                  |
| -------- | ----------------------------------------------------- |
| 主机     | `10.231.71.2`，端口 `22`                              |
| 密钥登录 | 用户 `dev`，私钥 `.run/secrets/id_ed25519` 的绝对路径 |
| 密码登录 | 用户 `ops`，密码在 `.run/secrets/password`            |
| 目录     | `/data/app`                                           |

## 代码在哪

| 位置                                                           | 内容                                                  |
| -------------------------------------------------------------- | ----------------------------------------------------- |
| `crates/protocol`                                              | A、B 之间的帧格式和消息                               |
| `crates/helper`                                                | 在 B 上运行的执行器和监护进程（静态 musl 程序）       |
| `crates/host`                                                  | 本机端：共用的 ssh 连接、密码应答、七个工具、HTTP MCP |
| `crates/askpass`                                               | ssh 要密码时启动的小程序                              |
| `server-b/`                                                    | 测试服务器镜像和有一个 bug 的示例项目                 |
| `scripts/verify.py`                                            | 自动验证                                              |
| `scripts/smoke.py`                                             | 在任何电脑上检查登录、执行命令和断线重连              |
| `gates/`                                                       | 补测的三项门禁：脚本和记录，结论见 [门禁补测.md](门禁补测.md) |
| 仓库里的 `crates/backend/src/remote*`、`packages/app-shell` 等 | Ora 界面接入                                          |

## 没有做

- 只读文件面板：右上角的"文件""变更"还没有接到服务器。
- 界面：设置页、重连横幅、"运行中的命令"列表、会话开始后的状态按钮、记住密码（密码只在内存里，重启 Ora 后要重新输入）。
- `remote_job` 显示成单独的卡片，没有并进原命令的卡片。
- 协议没有流量控制和二进制帧；命令输出没有 64 MiB 上限，操作记录不清理。
- Ora 本机那份操作记录只写日志，没有进数据库；Ora 重启后不会主动核对。
- Skill 同步、`@文件` 展开、并发命令上限、`systemd-run`。
- 跳板机、`ssh-agent`、动态验证码都没有验证。
