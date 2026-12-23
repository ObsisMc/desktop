//! 每台服务器一条长期 ssh 连接：登录、上传执行器、心跳、自动重连。
use crate::askpass;
use ora_remote_protocol::{Request, Response, RpcError, check_head, encode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, timeout, timeout_at};

/// 密码或私钥口令。Debug 不显示内容，也不能被序列化。
#[derive(Clone)]
pub struct Secret(Arc<str>);

impl Secret {
    pub fn new(value: String) -> Self {
        Self(value.into())
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(***)")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Auth {
    /// path 为空时由 ssh 自己找（config、ssh-agent、默认密钥）。
    Key { path: Option<PathBuf> },
    Password,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ServerSpec {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: Auth,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Reach,
    HostKey,
    Login,
    System,
    Install,
}

#[derive(Clone, Debug, Serialize)]
pub struct ConnError {
    pub step: Step,
    pub code: &'static str,
    pub message: String,
    /// code 为 unknown_host 时，等待用户确认的指纹。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
}

impl ConnError {
    fn new(step: Step, code: &'static str, message: impl Into<String>) -> Self {
        Self { step, code, message: message.into(), fingerprint: None }
    }
    /// 网络类问题值得自动重试；登录和系统类问题重试没有用，还可能锁账号。
    fn transient(&self) -> bool {
        matches!(self.code, "unreachable" | "timeout" | "lost")
    }
}

#[derive(Clone)]
pub enum ConnState {
    Disconnected,
    Connecting,
    Ready(Arc<Live>),
    Reconnecting(String),
    NeedLogin(ConnError),
    Failed(ConnError),
}

impl ConnState {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Disconnected => "disconnected",
            Self::Connecting => "connecting",
            Self::Ready(_) => "ready",
            Self::Reconnecting(_) => "reconnecting",
            Self::NeedLogin(_) => "need_login",
            Self::Failed(_) => "failed",
        }
    }
}

#[derive(Debug)]
pub enum CallError {
    /// 连接断了，不知道对方收没收到。
    Lost,
    Timeout,
    Rpc(RpcError),
}

type Pending = Arc<Mutex<Option<HashMap<u64, oneshot::Sender<Response>>>>>;

/// 一条已握手的连接。
pub struct Live {
    pub epoch: u64,
    pub ssh_pid: Option<u32>,
    pub env: Value,
    pub uploaded: bool,
    next: AtomicU64,
    tx: mpsc::UnboundedSender<Vec<u8>>,
    pending: Pending,
    closed: watch::Receiver<bool>,
    kill: Mutex<Option<oneshot::Sender<()>>>,
}

impl Live {
    pub async fn call(&self, method: &str, params: Value, limit: Duration) -> Result<Value, CallError> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        match self.pending.lock().unwrap().as_mut() {
            Some(map) => map.insert(id, tx),
            None => return Err(CallError::Lost),
        };
        self.tx.send(encode(&Request { id, method: method.into(), params })).map_err(|_| CallError::Lost)?;
        match timeout(limit, rx).await {
            Ok(Ok(Response { ok: Some(ok), .. })) => Ok(ok),
            Ok(Ok(Response { err, .. })) => {
                Err(CallError::Rpc(err.unwrap_or_else(|| RpcError::new("bad_response", "空响应"))))
            }
            Ok(Err(_)) => Err(CallError::Lost),
            Err(_) => {
                if let Some(map) = self.pending.lock().unwrap().as_mut() {
                    map.remove(&id);
                }
                Err(CallError::Timeout)
            }
        }
    }

    fn close(&self) {
        if let Some(kill) = self.kill.lock().unwrap().take() {
            let _ = kill.send(());
        }
    }
}

/// 连接需要的外部条件，与具体服务器无关。
pub struct ConnEnv {
    /// 0700 目录：代次、电脑编号、known_hosts、诊断日志。
    pub data_dir: PathBuf,
    pub askpass: PathBuf,
    /// 架构（uname -m）→ 执行器文件。
    pub helpers: HashMap<String, PathBuf>,
    pub ssh_program: PathBuf,
    /// 指定后 ssh 不读用户自己的配置；原型用它隔离测试环境。
    pub ssh_config: Option<PathBuf>,
}

enum Command {
    Connect { secret: Option<Secret>, trust: Option<String> },
    Disconnect,
}

pub struct Connection {
    pub spec: ServerSpec,
    state: watch::Receiver<ConnState>,
    commands: mpsc::UnboundedSender<Command>,
}

impl Connection {
    pub fn new(spec: ServerSpec, env: Arc<ConnEnv>) -> Arc<Self> {
        let (state_tx, state) = watch::channel(ConnState::Disconnected);
        let (commands, rx) = mpsc::unbounded_channel();
        tokio::spawn(drive(spec.clone(), env, state_tx, rx));
        Arc::new(Self { spec, state, commands })
    }

    pub fn state(&self) -> ConnState {
        self.state.borrow().clone()
    }

    /// 登录并等到有明确结果。已经连上时直接返回，不重新登录。
    pub async fn connect(&self, secret: Option<Secret>, trust: Option<String>) -> Result<Arc<Live>, ConnError> {
        if let ConnState::Ready(live) = self.state() {
            return Ok(live);
        }
        let mut state = self.state.clone();
        state.mark_unchanged();
        let _ = self.commands.send(Command::Connect { secret, trust });
        loop {
            if state.changed().await.is_err() {
                return Err(ConnError::new(Step::Reach, "closed", "连接管理已停止"));
            }
            match state.borrow_and_update().clone() {
                ConnState::Ready(live) => return Ok(live),
                ConnState::NeedLogin(e) | ConnState::Failed(e) => return Err(e),
                _ => {}
            }
        }
    }

    pub fn disconnect(&self) {
        let _ = self.commands.send(Command::Disconnect);
    }

    /// 等到可用；需要人处理的状态立即返回，不占用等待时间。
    pub async fn ready(&self, deadline: Instant) -> Result<Arc<Live>, RpcError> {
        let mut state = self.state.clone();
        if matches!(self.state(), ConnState::Reconnecting(_)) {
            let _ = self.commands.send(Command::Connect { secret: None, trust: None });
        }
        loop {
            let now = state.borrow_and_update().clone();
            let waiting = match now {
                ConnState::Ready(live) if !*live.closed.borrow() => return Ok(live),
                ConnState::Ready(_) => "连接刚刚断开".to_owned(),
                ConnState::Connecting => "正在连接".to_owned(),
                ConnState::Reconnecting(why) => format!("正在重连，上次失败原因：{why}"),
                ConnState::Disconnected => return Err(RpcError::new("remote_unavailable", "尚未连接服务器，需要用户在 Ora 里重新连接")),
                ConnState::NeedLogin(e) => return Err(RpcError::new("remote_login_required", e.message)),
                ConnState::Failed(e) => return Err(RpcError::new("remote_unavailable", e.message)),
            };
            if !matches!(timeout_at(deadline, state.changed()).await, Ok(Ok(()))) {
                return Err(RpcError::new("remote_unavailable", waiting));
            }
        }
    }
}

async fn drive(spec: ServerSpec, env: Arc<ConnEnv>, state: watch::Sender<ConnState>, mut commands: mpsc::UnboundedReceiver<Command>) {
    let log = env.data_dir.join("host.log");
    let set = |next: ConnState| {
        let mut line = json!({ "server": spec.id, "state": next.label() });
        match &next {
            ConnState::Ready(l) => {
                line["ssh_pid"] = json!(l.ssh_pid);
                line["epoch"] = json!(l.epoch);
                line["uploaded"] = json!(l.uploaded);
            }
            ConnState::NeedLogin(e) | ConnState::Failed(e) => line["error"] = json!(e),
            ConnState::Reconnecting(why) => line["why"] = json!(why),
            _ => {}
        }
        crate::log_line(&log, line);
        state.send_replace(next);
    };
    // 密码只留在这个任务的内存里，供自动重连使用；被拒绝后立刻丢弃。
    let (mut secret, mut trust) = (None, None);
    'idle: loop {
        match commands.recv().await {
            None => return,
            Some(Command::Disconnect) => continue,
            Some(Command::Connect { secret: s, trust: t }) => {
                secret = s.or(secret);
                trust = t.or(trust);
            }
        }
        let (mut ever_ready, mut attempt) = (false, 0u32);
        loop {
            if !ever_ready {
                set(ConnState::Connecting);
            }
            let established = tokio::select! {
                r = establish(&spec, &env, secret.clone(), trust.clone()) => r,
                Some(Command::Disconnect) = commands.recv() => {
                    set(ConnState::Disconnected);
                    continue 'idle;
                }
            };
            let why = match established {
                Ok(live) => {
                    let live = Arc::new(live);
                    (ever_ready, attempt) = (true, 0);
                    set(ConnState::Ready(live.clone()));
                    if !hold(&live, &mut commands).await {
                        live.close();
                        set(ConnState::Disconnected);
                        continue 'idle;
                    }
                    live.close();
                    "连接中断".to_owned()
                }
                Err(e) if ever_ready && e.transient() => e.message,
                Err(e) => {
                    let login = e.step == Step::Login;
                    if login {
                        secret = None;
                    }
                    set(if login { ConnState::NeedLogin(e) } else { ConnState::Failed(e) });
                    continue 'idle;
                }
            };
            set(ConnState::Reconnecting(why));
            let base = 1000u64 << attempt.min(5);
            attempt += 1;
            let delay = Duration::from_millis(base.min(30_000) + uuid::Uuid::new_v4().as_u128() as u64 % 300);
            tokio::select! {
                () = tokio::time::sleep(delay) => {}
                Some(c) = commands.recv() => {
                    if matches!(c, Command::Disconnect) {
                        set(ConnState::Disconnected);
                        continue 'idle;
                    }
                    // 有工具在等：不等退避时间走完，立即重连。
                }
            }
        }
    }
}

/// 保持心跳直到断线；返回 false 表示用户主动断开。
async fn hold(live: &Live, commands: &mut mpsc::UnboundedReceiver<Command>) -> bool {
    let mut closed = live.closed.clone();
    let mut missed = 0;
    loop {
        tokio::select! {
            () = async { let _ = closed.wait_for(|c| *c).await; } => return true,
            c = commands.recv() => {
                if !matches!(c, Some(Command::Connect { .. })) {
                    let _ = live.call("helper/shutdown", Value::Null, Duration::from_millis(300)).await;
                    return false;
                }
            }
            () = tokio::time::sleep(Duration::from_secs(5)) => {
                // 每 10 秒一轮（间隔 5 秒 + 最多等 5 秒），连续 3 轮没有回应判定断线。
                match live.call("helper/ping", Value::Null, Duration::from_secs(5)).await {
                    Ok(_) => missed = 0,
                    Err(_) => missed += 1,
                }
                if missed >= 3 {
                    return true;
                }
            }
        }
    }
}

/// 登录后在 B 上运行的引导脚本。它整个放在单引号里，所以自身不能含单引号。
/// umask 只在安装时收紧，之后还原，否则用户命令创建的文件权限会变。
const BOOTSTRAP: &str = r#"printf "\n%s %s %s\n" "@NONCE@" "$(uname -s)" "$(uname -m)"
IFS=" " read -r sha size || exit 1
u=$(umask); umask 077
b="$HOME/.ora-remote/bin/1-$(printf %.12s "$sha")"; f="$b/ora-remote-helper"
fail() { echo "ERR $*" | tr "\n" " "; echo; exit 1; }
m=$(mkdir -p "$b" 2>&1) || fail "mkdir $m"
sum() { sha256sum "$1" 2>/dev/null | cut -d" " -f1; }
if [ "$(sum "$f")" != "$sha" ]; then
  echo NEED; t="$f.$$"
  head -c "$size" > "$t" || fail "write"
  [ "$(sum "$t")" = "$sha" ] || { rm -f "$t"; fail "hash"; }
  chmod 700 "$t" && mv -f "$t" "$f" || fail "rename"
fi
m=$("$f" version 2>&1) || fail "noexec $m"
umask "$u"
echo OK
exec "$f" serve"#;

/// ssh 标准错误里能看出的进度。
#[derive(Default)]
struct Diag {
    reached: bool,
    authenticated: bool,
    host_key_changed: bool,
    lines: Vec<String>,
}

async fn establish(spec: &ServerSpec, env: &ConnEnv, secret: Option<Secret>, trust: Option<String>) -> Result<Live, ConnError> {
    for part in [&spec.host, &spec.user] {
        if part.is_empty() || part.starts_with('-') || part.contains(char::is_whitespace) {
            return Err(ConnError::new(Step::Reach, "bad_address", "主机名或用户名不合法"));
        }
    }
    let internal = |e: std::io::Error| ConnError::new(Step::Reach, "internal", e.to_string());
    let ask = askpass::start(&env.askpass, spec.clone(), secret, trust)
        .map_err(|e| ConnError::new(Step::HostKey, "askpass", format!("无法准备密码应答程序：{e}")))?;
    let nonce = format!("ORA{}", uuid::Uuid::new_v4().simple());
    let mut cmd = tokio::process::Command::new(&env.ssh_program);
    if let Some(config) = &env.ssh_config {
        cmd.arg("-F").arg(config);
    }
    cmd.arg("-T").args(["-p", &spec.port.to_string(), "-l", &spec.user]);
    let mut opt = |o: String| {
        cmd.args(["-o", &o]);
    };
    for o in [
        "RequestTTY=no", "RemoteCommand=none", "ServerAliveInterval=15", "ServerAliveCountMax=3",
        "NumberOfPasswordPrompts=1", "ForwardAgent=no", "ForwardX11=no", "ClearAllForwardings=yes",
        "PermitLocalCommand=no", "ControlMaster=no", "ControlPath=none", "ConnectTimeout=15",
        "StrictHostKeyChecking=ask", "LogLevel=DEBUG1",
    ] {
        opt(o.into());
    }
    // 原型把 known_hosts 放在自己的数据目录里，不动用户的 ~/.ssh。
    // 加引号并统一用正斜杠：Windows 的用户目录常带空格，反斜杠在引号里会被当成转义。
    let known_hosts = env.data_dir.join("known_hosts").to_string_lossy().into_owned();
    let known_hosts = if cfg!(windows) { known_hosts.replace('\\', "/") } else { known_hosts };
    opt(format!("UserKnownHostsFile=\"{known_hosts}\""));
    match &spec.auth {
        Auth::Password => {
            opt("PreferredAuthentications=password,keyboard-interactive".into());
            opt("PubkeyAuthentication=no".into());
        }
        Auth::Key { path } => {
            opt("PreferredAuthentications=publickey".into());
            if let Some(path) = path {
                opt("IdentitiesOnly=yes".into());
                cmd.arg("-i").arg(path);
            }
        }
    }
    let script = BOOTSTRAP.replace("@NONCE@", &nonce);
    cmd.arg("--").arg(&spec.host).arg(format!("exec sh -c '{script}'"));
    cmd.env("SSH_ASKPASS", &ask.program).env("SSH_ASKPASS_REQUIRE", "force");
    // 早于 8.4 的 ssh（Windows 10 自带的 8.1）不认识 REQUIRE，要有 DISPLAY 才会用 askpass。
    if std::env::var_os("DISPLAY").is_none() {
        cmd.env("DISPLAY", "ora:0");
    }
    // CREATE_NO_WINDOW：不闪出控制台窗口，也让 ssh 找不到终端，只能走 askpass。
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    cmd.env("ORA_ASKPASS_ADDR", &ask.address).env("ORA_ASKPASS_TOKEN", &ask.token);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| ConnError::new(Step::Reach, "no_ssh", format!("无法启动 ssh：{e}")))?;

    let diag = Arc::new(Mutex::new(Diag::default()));
    let mut errors = BufReader::new(child.stderr.take().unwrap()).lines();
    let stderr_done = tokio::spawn({
        let diag = diag.clone();
        async move {
            while let Ok(Some(line)) = errors.next_line().await {
                let mut d = diag.lock().unwrap();
                d.reached |= line.contains("Connection established");
                d.authenticated |= line.contains("Authenticated to");
                d.host_key_changed |= line.contains("HOST IDENTIFICATION HAS CHANGED");
                if !line.starts_with("debug1:") && d.lines.len() < 50 {
                    d.lines.push(line);
                }
            }
        }
    });
    let (mut stdin, mut stdout) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
    // 登录和引导的整体期限；执行器上传单独计时。
    let ready = timeout(Duration::from_secs(30), bootstrap(&mut stdin, &mut stdout, &nonce, env)).await;
    let uploaded = match ready {
        Ok(Ok(uploaded)) => uploaded,
        Ok(Err(Some(e))) => return Err(e),
        Ok(Err(None)) => {
            let _ = timeout(Duration::from_secs(3), child.wait()).await;
            let _ = timeout(Duration::from_secs(1), stderr_done).await;
            return Err(explain(spec, &ask.program, &diag.lock().unwrap(), &ask.asked.lock().unwrap()));
        }
        Err(_) => {
            let d = diag.lock().unwrap();
            let step = if d.authenticated { Step::System } else if d.reached { Step::Login } else { Step::Reach };
            return Err(ConnError::new(step, "timeout", "30 秒内没有完成连接"));
        }
    };

    let epoch = next_epoch(env, &spec.id).map_err(internal)?;
    let mut live = start_live(child, stdin, stdout, epoch, uploaded);
    let wait = Duration::from_secs(10);
    let failed = |e: CallError| {
        ConnError::new(Step::Install, if matches!(e, CallError::Rpc(_)) { "hello" } else { "lost" }, format!("执行器握手失败：{e:?}"))
    };
    live.call("helper/hello", json!({ "client": format!("{}-{}", client_id(env).map_err(internal)?, spec.id), "epoch": epoch }), wait).await.map_err(failed)?;
    live.env = live.call("env/info", Value::Null, wait).await.map_err(failed)?;
    Ok(live)
}

/// Err(None) 表示 ssh 自己结束了，原因要从它的标准错误里找。
async fn bootstrap(stdin: &mut ChildStdin, stdout: &mut BufReader<ChildStdout>, nonce: &str, env: &ConnEnv) -> Result<bool, Option<ConnError>> {
    let mut line = String::new();
    // 标记之前的内容是登录 shell 的杂音，丢弃。
    let hello = loop {
        line.clear();
        if stdout.read_line(&mut line).await.map_err(|_| None)? == 0 {
            return Err(None);
        }
        if let Some(rest) = line.trim_end().strip_prefix(nonce) {
            break rest.trim().to_owned();
        }
    };
    let (os, arch) = hello.split_once(' ').unwrap_or((&hello, ""));
    if os != "Linux" {
        return Err(Some(ConnError::new(Step::System, "unsupported_os", format!("服务器是 {os}，目前只支持 Linux"))));
    }
    let Some(path) = env.helpers.get(arch) else {
        return Err(Some(ConnError::new(Step::System, "unsupported_arch", format!("没有适合 {arch} 的执行器"))));
    };
    let install = |m: String| Some(ConnError::new(Step::Install, "install", m));
    let binary = tokio::fs::read(path).await.map_err(|e| install(e.to_string()))?;
    let sha: String = Sha256::digest(&binary).iter().map(|b| format!("{b:02x}")).collect();
    stdin.write_all(format!("{sha} {}\n", binary.len()).as_bytes()).await.map_err(|_| None)?;
    let mut uploaded = false;
    loop {
        line.clear();
        if stdout.read_line(&mut line).await.map_err(|_| None)? == 0 {
            return Err(None);
        }
        match line.trim_end() {
            "OK" => return Ok(uploaded),
            "NEED" => {
                stdin.write_all(&binary).await.map_err(|_| None)?;
                stdin.flush().await.map_err(|_| None)?;
                uploaded = true;
            }
            other => return Err(install(format!("安装执行器失败：{other}"))),
        }
    }
}

/// 把 ssh 的失败翻译成"哪一步、为什么"。
fn explain(spec: &ServerSpec, askpass: &Path, d: &Diag, asked: &askpass::Asked) -> ConnError {
    let last = d.lines.last().cloned().unwrap_or_default();
    if d.host_key_changed {
        return ConnError::new(Step::HostKey, "host_key_changed", "服务器的主机指纹变了，可能是重装，也可能有人冒充。已停止连接。");
    }
    if let Some(fingerprint) = &asked.unknown_host {
        let mut e = ConnError::new(Step::HostKey, "unknown_host", format!("首次连接，请确认主机指纹：{fingerprint}"));
        e.fingerprint = Some(fingerprint.clone());
        return e;
    }
    if !d.reached {
        let message = if last.contains("Could not resolve") {
            format!("无法解析主机名 {}", spec.host)
        } else if last.contains("refused") {
            format!("{}:{} 拒绝连接", spec.host, spec.port)
        } else {
            format!("连不上 {}:{}：{last}", spec.host, spec.port)
        };
        return ConnError::new(Step::Reach, "unreachable", message);
    }
    // ssh 启动不了应答程序时，会当作用户拒绝了指纹或输入了空密码，它自己的报错会让人误解。
    let host_key_refused = d.lines.iter().any(|l| l.contains("Host key verification failed"));
    let not_started = d.lines.iter().find(|l| l.contains("ssh_askpass:"));
    if !asked.contacted && (host_key_refused || not_started.is_some()) {
        let step = if host_key_refused { Step::HostKey } else { Step::Login };
        let reason = not_started.map(|l| format!("（{l}）")).unwrap_or_default();
        return ConnError::new(step, "askpass", format!("ssh 启动不了密码应答程序，无法确认指纹或输入密码：{}{reason}", askpass.display()));
    }
    if !d.authenticated {
        let denied = d.lines.iter().any(|l| l.contains("Permission denied"));
        let message = match &spec.auth {
            _ if asked.other.is_some() => format!("服务器还要求其他验证，目前不支持：{}", asked.other.as_deref().unwrap_or("")),
            Auth::Password if asked.secret_missing => "需要输入密码".into(),
            Auth::Password if denied => "密码错误，或服务器不允许密码登录".into(),
            Auth::Key { .. } if asked.secret_missing => "需要私钥口令，或口令不对".into(),
            Auth::Key { .. } if d.lines.iter().any(|l| l.contains("UNPROTECTED PRIVATE KEY")) => "私钥文件权限过宽，ssh 拒绝使用".into(),
            Auth::Key { .. } if denied => "服务器不接受这个密钥".into(),
            // 登录途中断开按断线处理，不能当成密码错误。
            _ => return ConnError::new(Step::Reach, "lost", format!("登录途中连接断开：{last}")),
        };
        return ConnError::new(Step::Login, "login", message);
    }
    ConnError::new(Step::System, "lost", format!("登录后连接断开：{last}"))
}

/// 起三个任务：写、读、以及在被要求时结束 ssh。
fn start_live(mut child: Child, mut stdin: ChildStdin, mut stdout: BufReader<ChildStdout>, epoch: u64, uploaded: bool) -> Live {
    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let (closed_tx, closed) = watch::channel(false);
    let (kill, killed) = oneshot::channel();
    let pending: Pending = Arc::new(Mutex::new(Some(HashMap::new())));
    let ssh_pid = child.id();
    tokio::spawn(async move {
        while let Some(frame) = rx.recv().await {
            if stdin.write_all(&frame).await.is_err() || stdin.flush().await.is_err() {
                break;
            }
        }
    });
    tokio::spawn({
        let pending = pending.clone();
        async move {
            let read = async {
                loop {
                    let mut head = [0u8; 5];
                    stdout.read_exact(&mut head).await?;
                    let mut body = vec![0; check_head(&head)?];
                    stdout.read_exact(&mut body).await?;
                    let response: Response = serde_json::from_slice(&body)?;
                    if let Some(tx) = pending.lock().unwrap().as_mut().and_then(|m| m.remove(&response.id)) {
                        let _ = tx.send(response);
                    }
                }
                #[allow(unreachable_code)]
                Ok::<(), std::io::Error>(())
            };
            tokio::select! {
                _ = read => {}
                _ = killed => {}
            }
            // 丢掉所有等待者，它们会得到 Lost。
            pending.lock().unwrap().take();
            let _ = child.kill().await;
            let _ = closed_tx.send(true);
        }
    });
    Live { epoch, ssh_pid, env: Value::Null, uploaded, next: AtomicU64::new(1), tx, pending, closed, kill: Mutex::new(Some(kill)) }
}

/// 代次落盘后才使用，Ora 重启后也只增不减。
fn next_epoch(env: &ConnEnv, server: &str) -> std::io::Result<u64> {
    let path = env.data_dir.join(format!("epoch-{server}"));
    let next = std::fs::read_to_string(&path).ok().and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0) + 1;
    std::fs::write(path, next.to_string())?;
    Ok(next)
}

/// 这台电脑的编号，区分用同一账号登录 B 的多台电脑。B 上的目录再加连接编号：
/// 同一台电脑用同一账号建两条连接时，两边的代次各自计数，否则会互相踢掉。
pub(crate) fn client_id(env: &ConnEnv) -> std::io::Result<String> {
    let path = env.data_dir.join("client-id");
    if let Ok(id) = std::fs::read_to_string(&path) {
        return Ok(id.trim().into());
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    std::fs::write(path, &id)?;
    Ok(id)
}
