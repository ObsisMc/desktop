//! 远程工具层：七个工具、会话绑定、断线后的核对。不知道 HTTP，也不知道具体是哪个 Agent。
use crate::conn::{CallError, ConnEnv, ConnError, ConnState, Connection, Live, Secret, ServerSpec};
use ora_remote_protocol::{OpPhase, OpState, RpcError};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::time::Instant;

const REQUEST: Duration = Duration::from_secs(30);
const MAX_OUTPUT: u64 = 24 * 1024;

pub struct HostConfig {
    pub env: ConnEnv,
    /// 一次工具调用最多等多久，设计值 45 秒。
    pub call_budget: Duration,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Endpoint {
    pub url: String,
    pub token: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Diff {
    pub path: String,
    pub old: Option<String>,
    pub new: String,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum FactStatus {
    Running,
    Completed,
    Failed,
}

/// 一次工具调用实际发生了什么，供界面补全聊天卡片。
#[derive(Clone, Debug, Serialize)]
pub struct Fact {
    pub session: String,
    /// Agent 给这次调用的编号；没有时界面退回普通卡片。
    pub call_id: Option<String>,
    /// remote_job、remote_stop 指向原命令那次调用。
    pub origin_call_id: Option<String>,
    pub tool: String,
    pub server: String,
    pub root: String,
    pub title: String,
    pub path: Option<String>,
    pub status: FactStatus,
    pub text: String,
    pub diff: Option<Diff>,
    pub exit_code: Option<i32>,
    pub job_id: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SessionInfo {
    pub server: String,
    pub root: String,
}

struct Job {
    call_id: Option<String>,
    command: String,
}

pub(crate) struct Session {
    key: String,
    conn: Arc<Connection>,
    server: String,
    root: String,
    /// 本会话读过的文件 → 当时的内容哈希。
    seen: Mutex<HashMap<String, String>>,
    jobs: Mutex<HashMap<String, Job>>,
}

pub struct Host {
    env: Arc<ConnEnv>,
    budget: Duration,
    port: u16,
    connections: Mutex<HashMap<String, Arc<Connection>>>,
    /// 令牌的哈希 → 会话。
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    facts: broadcast::Sender<Fact>,
    /// 最近的执行事实，按（会话，调用编号）取。HTTP 响应发出前就已写入，界面一定查得到。
    recent: Mutex<VecDeque<Fact>>,
}

pub(crate) struct ToolResult {
    pub text: String,
    pub is_error: bool,
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// POSIX 路径，按项目目录解析；始终是字符串，不经过本机的路径类型。
fn resolve(root: &str, path: &str) -> String {
    let joined = if path.starts_with('/') { path.to_owned() } else { format!("{root}/{path}") };
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    format!("/{}", parts.join("/"))
}

impl Host {
    /// 启动本机 HTTP MCP 服务。必须在 tokio 运行时里调用。
    pub async fn start(config: HostConfig) -> std::io::Result<Arc<Self>> {
        let mut dir = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
        dir.recursive(true).create(&config.env.data_dir)?;
        // 先生成编号，避免两条连接同时首次启动时各写一份。
        crate::conn::client_id(&config.env)?;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let host = Arc::new(Self {
            env: Arc::new(config.env),
            budget: config.call_budget,
            port: listener.local_addr()?.port(),
            connections: Mutex::default(),
            sessions: Mutex::default(),
            facts: broadcast::channel(1024).0,
            recent: Mutex::default(),
        });
        tokio::spawn(crate::mcp::serve(host.clone(), listener));
        Ok(host)
    }

    /// 同一台服务器只有一个 Connection；登录信息改变时换新的，只改显示名不断开。
    pub fn connection(&self, spec: &ServerSpec) -> Arc<Connection> {
        let mut map = self.connections.lock().unwrap();
        if let Some(existing) = map.get(&spec.id) {
            if (ServerSpec { name: existing.spec.name.clone(), ..spec.clone() }) == existing.spec {
                return existing.clone();
            }
            existing.disconnect();
        }
        let conn = Connection::new(spec.clone(), self.env.clone());
        map.insert(spec.id.clone(), conn.clone());
        conn
    }

    pub async fn connect(&self, spec: &ServerSpec, secret: Option<Secret>, trust: Option<String>) -> Result<Arc<Live>, ConnError> {
        self.connection(spec).connect(secret, trust).await
    }

    pub fn state(&self, server_id: &str) -> Option<ConnState> {
        self.connections.lock().unwrap().get(server_id).map(|c| c.state())
    }

    /// 给会话签发新的地址和令牌；同一会话的旧令牌立即失效。
    pub fn open_session(&self, key: &str, spec: &ServerSpec, root: &str) -> Endpoint {
        let conn = self.connection(spec);
        let token = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|_, s| s.key != key);
        let session = Session {
            key: key.into(),
            conn,
            server: spec.name.clone(),
            root: resolve("/", root),
            seen: Mutex::default(),
            jobs: Mutex::default(),
        };
        sessions.insert(hex(token.as_bytes()), Arc::new(session));
        Endpoint { url: format!("http://127.0.0.1:{}/mcp", self.port), token }
    }

    pub fn fact(&self, session: &str, call_id: &str) -> Option<Fact> {
        let recent = self.recent.lock().unwrap();
        recent.iter().rev().find(|f| f.session == session && f.call_id.as_deref() == Some(call_id)).cloned()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Fact> {
        self.facts.subscribe()
    }

    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    pub(crate) fn session(&self, token: &str) -> Option<Arc<Session>> {
        self.sessions.lock().unwrap().get(&hex(token.as_bytes())).cloned()
    }

    pub(crate) fn log(&self, value: Value) {
        crate::log_line(&self.env.data_dir.join("mcp.log"), value);
    }

    pub(crate) async fn call_tool(&self, session: Arc<Session>, tool: &str, args: Value, call_id: Option<String>) -> ToolResult {
        let mut fact = Fact {
            session: session.key.clone(),
            call_id: call_id.clone(),
            origin_call_id: None,
            tool: tool.into(),
            server: session.server.clone(),
            root: session.root.clone(),
            title: tool.into(),
            path: None,
            status: FactStatus::Completed,
            text: String::new(),
            diff: None,
            exit_code: None,
            job_id: None,
        };
        let call = Call { host: self, s: &session, deadline: Instant::now() + self.budget, call_id };
        let outcome = call.run(tool, args, &mut fact).await;
        let label = format!("[{}:{}]", session.server, session.root);
        let result = match outcome {
            Ok(text) => ToolResult { text: format!("{label} {text}"), is_error: false },
            Err(e) => {
                fact.status = FactStatus::Failed;
                ToolResult { text: format!("{label} {}：{}", e.code, e.message), is_error: true }
            }
        };
        fact.text = result.text.clone();
        self.log(json!({ "event": "tool", "session": session.key, "tool": tool, "call_id": fact.call_id,
            "error": result.is_error, "job": fact.job_id, "exit": fact.exit_code }));
        {
            let mut recent = self.recent.lock().unwrap();
            recent.push_back(fact.clone());
            if recent.len() > 500 {
                recent.pop_front();
            }
        }
        let _ = self.facts.send(fact);
        result
    }

    pub(crate) fn describe(&self, session: &Session) -> SessionInfo {
        SessionInfo { server: session.server.clone(), root: session.root.clone() }
    }
}

struct Call<'a> {
    host: &'a Host,
    s: &'a Session,
    deadline: Instant,
    call_id: Option<String>,
}

fn args<T: for<'de> Deserialize<'de>>(value: Value) -> Result<T, RpcError> {
    serde_json::from_value(value).map_err(|e| RpcError::new("bad_arguments", e.to_string()))
}

#[derive(Deserialize)]
struct ReadArgs {
    path: String,
    offset: Option<usize>,
    limit: Option<usize>,
}
#[derive(Deserialize)]
struct SearchArgs {
    mode: String,
    pattern: String,
    path: Option<String>,
}
#[derive(Deserialize)]
struct EditArgs {
    path: String,
    old_text: String,
    new_text: String,
}
#[derive(Deserialize)]
struct WriteArgs {
    path: String,
    content: String,
}
#[derive(Deserialize)]
struct ExecArgs {
    command: String,
    cwd: Option<String>,
    timeout_sec: Option<u64>,
    #[serde(default)]
    background: bool,
}
#[derive(Deserialize)]
struct JobArgs {
    job_id: String,
    after: Option<String>,
}

fn receipt<'v>(v: &'v Value, key: &str) -> Option<&'v str> {
    v[key].as_str()
}

impl Call<'_> {
    async fn run(&self, tool: &str, raw: Value, fact: &mut Fact) -> Result<String, RpcError> {
        match tool {
            "remote_read" => {
                let a: ReadArgs = args(raw)?;
                let path = resolve(&self.s.root, &a.path);
                (fact.title, fact.path) = (path.clone(), Some(path.clone()));
                let offset = a.offset.unwrap_or(1).max(1);
                let params = json!({ "path": path, "offset": offset, "limit": a.limit.unwrap_or(2000), "max_bytes": 256 * 1024 });
                let v = self.query("fs/read", params).await?;
                self.saw(&path, &v);
                let mut text = format!("{path} 第 {offset}–{} 行，共 {} 行", v["end_line"], v["total_lines"]);
                if v["truncated"] == true {
                    text += "（已截断，用 offset 继续读）";
                }
                Ok(format!("{text}\n{}", receipt(&v, "text").unwrap_or("")))
            }
            "remote_search" => {
                let a: SearchArgs = args(raw)?;
                fact.title = a.pattern.clone();
                let root = resolve(&self.s.root, a.path.as_deref().unwrap_or("."));
                let v = self.query("fs/search", json!({ "root": root, "mode": a.mode, "pattern": a.pattern, "max": 200 })).await?;
                let hits: Vec<&str> = v["hits"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                let more = if v["truncated"] == true { "（结果不完整，请缩小范围）" } else { "" };
                Ok(format!("在 {root} 找到 {} 条{more}\n{}", hits.len(), hits.join("\n")))
            }
            "remote_edit" => {
                let a: EditArgs = args(raw)?;
                let path = resolve(&self.s.root, &a.path);
                (fact.title, fact.path) = (path.clone(), Some(path.clone()));
                let Some(sha) = self.s.seen.lock().unwrap().get(&path).cloned() else {
                    return Err(RpcError::new("remote_not_read", format!("修改前要先用 remote_read 读取 {path}")));
                };
                let params = json!({ "path": path, "old_text": a.old_text, "new_text": a.new_text, "expected_sha": sha });
                let v = self.mutate("fs/apply_edit", params).await?;
                self.saw(&path, &v);
                fact.diff = Some(diff_of(&path, &v));
                Ok(format!("已修改 {path}"))
            }
            "remote_write" => {
                let a: WriteArgs = args(raw)?;
                let path = resolve(&self.s.root, &a.path);
                (fact.title, fact.path) = (path.clone(), Some(path.clone()));
                let sha = self.s.seen.lock().unwrap().get(&path).cloned();
                let v = self.mutate("fs/write", json!({ "path": path, "content": a.content, "expected_sha": sha })).await?;
                self.saw(&path, &v);
                fact.diff = Some(diff_of(&path, &v));
                Ok(format!("已{} {path}", if v["created"] == true { "新建" } else { "覆盖" }))
            }
            "remote_exec" => {
                let a: ExecArgs = args(raw)?;
                fact.title = a.command.clone();
                let op = self.op_id();
                let limit = if a.background { None } else { Some(a.timeout_sec.unwrap_or(1800).min(86_400)) };
                let cwd = resolve(&self.s.root, a.cwd.as_deref().unwrap_or("."));
                let job = Job { call_id: self.call_id.clone(), command: a.command.clone() };
                self.s.jobs.lock().unwrap().insert(op.clone(), job);
                fact.job_id = Some(op.clone());
                let mut params = json!({ "op": op, "command": a.command, "cwd": cwd, "timeout_sec": limit });
                params["op"] = json!(op);
                self.dispatch(&op, "exec/start", params).await?;
                let until = if a.background { self.deadline.min(Instant::now() + Duration::from_secs(2)) } else { self.deadline };
                self.follow(&op, (0, 0), until, fact).await
            }
            "remote_job" | "remote_stop" => {
                let a: JobArgs = args(raw)?;
                if let Some(job) = self.s.jobs.lock().unwrap().get(&a.job_id) {
                    fact.origin_call_id = job.call_id.clone();
                    fact.title = job.command.clone();
                }
                fact.job_id = Some(a.job_id.clone());
                if tool == "remote_stop" {
                    // 终止是幂等的，断线后可以重发。
                    self.query("exec/signal", json!({ "op": a.job_id })).await.map_err(unknown_job)?;
                }
                let after = a.after.as_deref().and_then(|s| s.split_once(':')).and_then(|(o, e)| Some((o.parse().ok()?, e.parse().ok()?)));
                self.follow(&a.job_id, after.unwrap_or((0, 0)), self.deadline, fact).await.map_err(unknown_job)
            }
            _ => Err(RpcError::new("unknown_tool", tool)),
        }
    }

    fn saw(&self, path: &str, v: &Value) {
        if let Some(sha) = receipt(v, "sha") {
            self.s.seen.lock().unwrap().insert(path.into(), sha.into());
        }
    }

    /// 有 Agent 的调用编号时由它推出操作编号，客户端重试就落到同一个操作上。
    fn op_id(&self) -> String {
        match &self.call_id {
            Some(id) => hex(format!("{}/{id}", self.s.key).as_bytes())[..16].to_owned(),
            None => uuid::Uuid::new_v4().simple().to_string()[..16].to_owned(),
        }
    }

    fn left(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    /// 没有副作用的请求：断线后重连并重试，直到时间用完。
    async fn query(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        loop {
            let live = self.s.conn.ready(self.deadline).await?;
            match live.call(method, params.clone(), REQUEST.min(self.left())).await {
                Ok(v) => return Ok(v),
                Err(CallError::Rpc(e)) => return Err(e),
                Err(CallError::Timeout) => return Err(RpcError::new("remote_timeout", "服务器没有及时响应")),
                Err(CallError::Lost) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
    }

    async fn mutate(&self, method: &str, mut params: Value) -> Result<Value, RpcError> {
        let op = self.op_id();
        params["op"] = json!(op);
        let v = self.dispatch(&op, method, params).await?;
        // 断线核对得到的是操作记录，直接请求得到的是结果本身；统一成结果。
        match serde_json::from_value::<OpState>(v["state"].clone()) {
            Err(_) => Ok(v),
            Ok(OpState { phase: OpPhase::Done, receipt: Some(r), .. }) => Ok(r),
            Ok(OpState { phase: OpPhase::Failed, receipt: Some(r), .. }) => Err(args(r)?),
            Ok(_) => Err(RpcError::new("remote_outcome_unknown", "写入结果未知，请重新读取文件确认")),
        }
    }

    /// 有副作用的请求只发一次。断线后按编号查询，绝不重发。
    async fn dispatch(&self, op: &str, method: &str, params: Value) -> Result<Value, RpcError> {
        let not_run = |e: RpcError| RpcError::new(&e.code, format!("{}。这次操作没有执行，也没有在本机执行。项目只在服务器上；本机即使有同名路径，也是另一份文件，不要改它来代替。请告诉用户服务器连不上，等恢复后再做。", e.message));
        let live = self.s.conn.ready(self.deadline).await.map_err(not_run)?;
        // 先记"已派发"，再发送。
        let log = |status: &str| {
            self.host.log(json!({ "event": "op", "op": op, "session": self.s.key, "method": method, "status": status, "epoch": live.epoch }));
        };
        log("dispatched");
        match live.call(method, params, REQUEST.min(self.left())).await {
            Ok(v) => {
                log("accepted");
                return Ok(v);
            }
            Err(CallError::Rpc(e)) => return Err(e),
            Err(CallError::Lost | CallError::Timeout) => {}
        }
        loop {
            log("reconciling");
            let unknown = || RpcError::new("remote_outcome_unknown", format!("派发后断线，结果未知，操作编号 {op}。先用 remote_job 查询，不要重新执行。"));
            tokio::time::sleep(Duration::from_millis(50)).await;
            let now = self.s.conn.ready(self.deadline).await.map_err(|_| unknown())?;
            match now.call("op/status", json!({ "op": op }), REQUEST.min(self.left())).await {
                Ok(v) => return Ok(v),
                // 新代次已经生效，旧执行器不能再创建记录，所以"没有记录"等于没有执行。
                Err(CallError::Rpc(e)) if e.code == "op_not_found" && now.epoch > live.epoch => {
                    return Err(RpcError::new("remote_unavailable", "发送时连接断开，已核对服务器：这次操作没有执行，可以重试。"));
                }
                Err(CallError::Rpc(_)) => return Err(unknown()),
                Err(_) if self.left().is_zero() => return Err(unknown()),
                Err(_) => {}
            }
        }
    }

    /// 等命令结束或时间用完，整理成给 Agent 的文字。
    async fn follow(&self, op: &str, from: (u64, u64), until: Instant, fact: &mut Fact) -> Result<String, RpcError> {
        // 命令已经在 B 上了，这里断线只影响查询。
        let v = loop {
            let wait = until.saturating_duration_since(Instant::now());
            let live = match self.s.conn.ready(until).await {
                Ok(live) => live,
                Err(e) if e.code == "remote_unavailable" && matches!(self.s.conn.state(), ConnState::Reconnecting(_)) => {
                    fact.status = FactStatus::Running;
                    return Ok(format!("正在重连服务器，命令的状态暂时未知（它在服务器上不受断线影响）。\n任务编号：{op}\n稍后用 remote_job 查询，不要重新执行。"));
                }
                Err(e) => return Err(e),
            };
            let params = json!({ "op": op, "wait_ms": wait.as_millis() as u64, "stdout_from": from.0, "stderr_from": from.1, "max_bytes": MAX_OUTPUT });
            match live.call("exec/wait", params, wait + Duration::from_secs(5)).await {
                Ok(v) => break v,
                Err(CallError::Rpc(e)) => return Err(e),
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        };
        let state: OpState = args(v["state"].clone())?;
        let mut text = match state.phase {
            OpPhase::Starting | OpPhase::Running => {
                fact.status = FactStatus::Running;
                format!("命令仍在运行\n任务编号：{op}\n用 remote_job 继续等待，after={}:{}", v["stdout_size"], v["stderr_size"])
            }
            OpPhase::Exited => format!("退出码 {}", state.exit_code.unwrap_or(-1)),
            OpPhase::Terminated => {
                let why = match state.reason.as_deref() {
                    Some("timeout") => "超时，已终止",
                    // 登出时清理进程的服务器，或服务器正在关机。
                    Some("system") => "没有做完：断线或关机时被服务器终止",
                    _ => "已终止",
                };
                format!("{why}，退出码 {}", state.exit_code.unwrap_or(-1))
            }
            OpPhase::Failed => return Err(RpcError::new("remote_exec_failed", state.reason.unwrap_or_default())),
            OpPhase::Unknown | OpPhase::Done => {
                fact.status = FactStatus::Failed;
                format!("结果未知：{}", state.reason.unwrap_or_default())
            }
        };
        fact.exit_code = state.exit_code;
        if !state.leftover.is_empty() {
            text += &format!("\n命令留下的后台进程仍在运行：{:?}，可用 remote_stop {op} 终止", state.leftover);
        }
        for (name, out) in [("stdout", &v["stdout"]), ("stderr", &v["stderr"])] {
            if let Some(out) = out.as_str().filter(|o| !o.is_empty()) {
                text += &format!("\n--- {name} ---\n{out}");
            }
        }
        Ok(text)
    }
}

fn unknown_job(e: RpcError) -> RpcError {
    if e.code == "op_not_found" { RpcError::new("remote_unknown_job", "服务器上没有这个任务编号") } else { e }
}

fn diff_of(path: &str, v: &Value) -> Diff {
    Diff { path: path.into(), old: receipt(v, "old").map(Into::into), new: receipt(v, "new").unwrap_or("").into() }
}
