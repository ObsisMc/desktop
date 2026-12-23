//! 有副作用的操作。每个操作一个目录，先独占创建记录，再执行；同一编号再次到达只返回已有结果。
use crate::files::{io_err, load_text, sha};
use crate::{Reply, proc};
use ora_remote_protocol::{OpPhase, OpState, RpcError};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[derive(Deserialize)]
pub struct Hello {
    pub client: String,
    pub epoch: u64,
}

pub struct Store {
    dir: PathBuf,
    epoch: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct CommandSpec {
    pub command: String,
    pub cwd: String,
    #[serde(default)]
    pub timeout_sec: Option<u64>,
}

#[derive(Deserialize)]
pub struct StartParam {
    op: String,
    #[serde(flatten)]
    spec: CommandSpec,
}

#[derive(Deserialize)]
pub struct OpParam {
    op: String,
}

#[derive(Deserialize)]
pub struct WaitParam {
    op: String,
    wait_ms: u64,
    #[serde(default)]
    stdout_from: u64,
    #[serde(default)]
    stderr_from: u64,
    max_bytes: u64,
}

#[derive(Serialize, Deserialize)]
pub struct EditParam {
    op: String,
    path: String,
    old_text: String,
    new_text: String,
    expected_sha: String,
}

#[derive(Serialize, Deserialize)]
pub struct WriteParam {
    op: String,
    path: String,
    content: String,
    /// 覆盖已有文件时必须给出上次读到的哈希；新建时为空。
    expected_sha: Option<String>,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as u64)
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> std::io::Result<T> {
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

/// 先写临时文件再改名，读的一方不会看到半个文件。
pub fn write_json(path: &Path, value: &impl Serialize) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let mut file = File::create(&tmp)?;
    file.write_all(&serde_json::to_vec(value)?)?;
    file.sync_all()?;
    std::fs::rename(tmp, path)
}

fn internal(e: std::io::Error) -> RpcError {
    io_err("操作记录", e)
}

fn fresh(phase: OpPhase) -> OpState {
    OpState {
        phase,
        exit_code: None,
        reason: None,
        supervisor: None,
        child: None,
        boot_id: None,
        started_at_ms: now_ms(),
        ended_at_ms: None,
        leftover: vec![],
        receipt: None,
    }
}

enum Claim {
    New(PathBuf),
    Existing(PathBuf),
}

impl Store {
    pub fn open(hello: Hello) -> Result<Self, RpcError> {
        let safe = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !safe(&hello.client) {
            return Err(RpcError::new("bad_params", "client"));
        }
        let home = std::env::var("HOME").map_err(|_| RpcError::new("no_home", "没有 HOME"))?;
        let dir = Path::new(&home).join(".ora-remote/clients").join(hello.client);
        DirBuilder::new().recursive(true).mode(0o700).create(dir.join("ops")).map_err(internal)?;
        let store = Self { dir, epoch: hello.epoch };
        let _lock = store.lock()?;
        if store.disk_epoch() > hello.epoch {
            return Err(RpcError::new("stale_epoch", "已有更新的连接"));
        }
        std::fs::write(store.dir.join("epoch"), hello.epoch.to_string()).map_err(internal)?;
        Ok(store)
    }

    fn disk_epoch(&self) -> u64 {
        std::fs::read_to_string(self.dir.join("epoch")).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0)
    }

    /// 代次检查和创建记录必须在同一把锁里，否则旧连接可能在新连接查询之后才创建。
    fn lock(&self) -> Result<File, RpcError> {
        let file = OpenOptions::new()
            .create(true).truncate(false).write(true).mode(0o600)
            .open(self.dir.join("lock")).map_err(internal)?;
        // 不用阻塞式加锁：NFSv4 客户端等锁时逐步拉长间隔，对方放开后可能还要等二十多秒。
        // 出错也不能往下走（没有锁服务、服务端断开），否则等于没有锁。
        let limit = Instant::now() + Duration::from_secs(10);
        while let Err(e) = crate::probe::flock(&file, libc::LOCK_EX | libc::LOCK_NB) {
            if e.kind() != std::io::ErrorKind::WouldBlock {
                return Err(RpcError::new("lock_failed", format!("{} 所在的位置不能可靠加锁：{e}", self.dir.display())));
            }
            if Instant::now() > limit {
                return Err(RpcError::new("lock_busy", "等锁超时，另一个执行器还没有放开"));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(file)
    }

    fn op_dir(&self, op: &str) -> Result<PathBuf, RpcError> {
        if op.is_empty() || !op.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(RpcError::new("bad_params", "操作编号不合法"));
        }
        Ok(self.dir.join("ops").join(op))
    }

    fn claim(&self, op: &str, spec: &Value) -> Result<Claim, RpcError> {
        let dir = self.op_dir(op)?;
        let _lock = self.lock()?;
        if dir.exists() {
            let old: Value = read_json(&dir.join("spec.json")).map_err(internal)?;
            if old != *spec {
                return Err(RpcError::new("op_conflict", "同一操作编号对应了不同的内容"));
            }
            return Ok(Claim::Existing(dir));
        }
        if self.disk_epoch() != self.epoch {
            return Err(RpcError::new("stale_epoch", "这条连接已被更新的连接取代"));
        }
        DirBuilder::new().mode(0o700).create(&dir).map_err(internal)?;
        write_json(&dir.join("spec.json"), spec).map_err(internal)?;
        write_json(&dir.join("state.json"), &fresh(OpPhase::Starting)).map_err(internal)?;
        Ok(Claim::New(dir))
    }

    pub fn start(&self, p: StartParam) -> Reply {
        let meta = std::fs::metadata(&p.spec.cwd).map_err(|e| io_err(&p.spec.cwd, e))?;
        if !meta.is_dir() {
            return Err(RpcError::new("not_directory", p.spec.cwd));
        }
        let (dir, reused) = match self.claim(&p.op, &serde_json::to_value(&p.spec).unwrap())? {
            Claim::Existing(dir) => (dir, true),
            Claim::New(dir) => {
                // 不用 current_exe()：另一条连接重新安装同一版本后，那个路径可能指向已删除的文件。
                let mut command = Command::new("/proc/self/exe");
                command.env_clear().envs(login_env().clone());
                // bash 发现由 sshd 启动且处在第一层时会读 .bashrc；声明已在第一层之内即可避免。
                command.env("SHLVL", "1");
                command.arg("supervise").arg(&dir).current_dir("/");
                command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
                // SAFETY: setsid 在 fork 之后可安全调用；让监护进程脱离 SSH 会话。
                unsafe {
                    command.pre_exec(|| {
                        libc::setsid();
                        Ok(())
                    });
                }
                let mut child = command.spawn().map_err(internal)?;
                std::thread::spawn(move || child.wait());
                let limit = Instant::now() + Duration::from_secs(5);
                while matches!(self.load(&dir)?.phase, OpPhase::Starting) && Instant::now() < limit {
                    std::thread::sleep(Duration::from_millis(10));
                }
                (dir, false)
            }
        };
        Ok(json!({ "state": self.load(&dir)?, "reused": reused }))
    }

    /// 读状态；记录说还在运行但监护进程已经不在时，如实改为"未知"。
    fn load(&self, dir: &Path) -> Result<OpState, RpcError> {
        let read = || read_json::<OpState>(&dir.join("state.json")).map_err(internal);
        let mut state = read()?;
        let lost = |s: &OpState| {
            matches!(s.phase, OpPhase::Running)
                && !(s.boot_id.as_deref() == Some(proc::boot_id().as_str())
                    && s.supervisor.as_ref().is_some_and(proc::alive))
        };
        if lost(&state) {
            // 监护进程可能恰好在两次读取之间写完结果并退出，重读一次再下结论。
            state = read()?;
            if lost(&state) {
                state.phase = OpPhase::Unknown;
                state.reason = Some("监护进程已不在，没有留下退出码".into());
                state.leftover = proc::marked(&dir.file_name().unwrap().to_string_lossy());
            }
        }
        Ok(state)
    }

    fn existing(&self, op: &str) -> Result<PathBuf, RpcError> {
        let dir = self.op_dir(op)?;
        if dir.exists() { Ok(dir) } else { Err(RpcError::new("op_not_found", "服务器上没有这个操作的记录")) }
    }

    /// 等到命令结束或时间用完，返回从给定位置开始的输出。
    pub fn wait(&self, p: WaitParam) -> Reply {
        let dir = self.existing(&p.op)?;
        let limit = Instant::now() + Duration::from_millis(p.wait_ms);
        let mut state = self.load(&dir)?;
        while !state.phase.is_final() && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(50));
            state = self.load(&dir)?;
        }
        let (stdout, stdout_size) = tail(&dir.join("stdout.log"), p.stdout_from, p.max_bytes)?;
        let (stderr, stderr_size) = tail(&dir.join("stderr.log"), p.stderr_from, p.max_bytes)?;
        Ok(json!({ "state": state, "stdout": stdout, "stderr": stderr, "stdout_size": stdout_size, "stderr_size": stderr_size }))
    }

    pub fn status(&self, p: OpParam) -> Reply {
        Ok(json!({ "state": self.load(&self.existing(&p.op)?)? }))
    }

    pub fn list(&self) -> Reply {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(self.dir.join("ops")).map_err(internal)?.filter_map(Result::ok) {
            let spec: Value = read_json(&entry.path().join("spec.json")).unwrap_or(Value::Null);
            if let Ok(state) = self.load(&entry.path())
                && (!state.phase.is_final() || !state.leftover.is_empty())
            {
                out.push(json!({ "op": entry.file_name().to_string_lossy(), "command": spec["command"], "state": state }));
            }
        }
        Ok(json!({ "running": out }))
    }

    /// 请监护进程终止命令；它不在时直接结束带标记的残留进程。
    pub fn stop(&self, p: OpParam) -> Reply {
        let dir = self.existing(&p.op)?;
        std::fs::write(dir.join("stop"), "").map_err(internal)?;
        let limit = Instant::now() + Duration::from_secs(10);
        loop {
            let state = self.load(&dir)?;
            if matches!(state.phase, OpPhase::Unknown) {
                // SAFETY: 只向带本操作标记的进程发信号。
                state.leftover.iter().for_each(|pid| unsafe {
                    libc::kill(*pid, libc::SIGKILL);
                });
            }
            if (state.phase.is_final() && state.leftover.is_empty()) || Instant::now() > limit {
                return Ok(json!({ "state": state }));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn edit(&self, p: EditParam) -> Reply {
        self.mutate(&p.op, serde_json::to_value(&p).unwrap(), || {
            let old = load_text(&p.path)?;
            check_sha(&p.path, &old, &p.expected_sha)?;
            match old.matches(&p.old_text).count() {
                1 if !p.old_text.is_empty() => {}
                0 => return Err(RpcError::new("no_match", format!("{} 里找不到 old_text", p.path))),
                n => return Err(RpcError::new("not_unique", format!("old_text 在 {} 里出现 {n} 次", p.path))),
            }
            let new = old.replacen(&p.old_text, &p.new_text, 1);
            replace_file(&p.path, &new)?;
            Ok(json!({ "sha": sha(new.as_bytes()), "old": old, "new": new, "created": false }))
        })
    }

    pub fn write(&self, p: WriteParam) -> Reply {
        self.mutate(&p.op, serde_json::to_value(&p).unwrap(), || {
            let old = match (load_text(&p.path), &p.expected_sha) {
                (Ok(old), Some(expected)) => {
                    check_sha(&p.path, &old, expected)?;
                    Some(old)
                }
                (Ok(_), None) => {
                    return Err(RpcError::new("not_read", format!("{} 已存在，覆盖前要先读取", p.path)));
                }
                (Err(e), _) if e.code == "not_found" => None,
                (Err(e), _) => return Err(e),
            };
            if let Some(parent) = Path::new(&p.path).parent() {
                std::fs::create_dir_all(parent).map_err(|e| io_err(&p.path, e))?;
            }
            replace_file(&p.path, &p.content)?;
            Ok(json!({ "sha": sha(p.content.as_bytes()), "created": old.is_none(), "old": old, "new": p.content }))
        })
    }

    fn mutate(&self, op: &str, spec: Value, run: impl FnOnce() -> Reply) -> Reply {
        let dir = match self.claim(op, &spec)? {
            Claim::Existing(dir) => dir,
            Claim::New(dir) => {
                let mut state = fresh(OpPhase::Done);
                match run() {
                    Ok(receipt) => state.receipt = Some(receipt),
                    Err(e) => {
                        state.phase = OpPhase::Failed;
                        state.receipt = serde_json::to_value(e).ok();
                    }
                }
                state.ended_at_ms = Some(now_ms());
                write_json(&dir.join("state.json"), &state).map_err(internal)?;
                dir
            }
        };
        let state = self.load(&dir)?;
        match (state.phase, state.receipt) {
            (OpPhase::Done, Some(receipt)) => Ok(receipt),
            (OpPhase::Failed, Some(e)) => {
                Err(serde_json::from_value(e).unwrap_or_else(|_| RpcError::new("io", "写入失败")))
            }
            // 执行器在写入中途退出：不能断言写没写成。
            _ => Err(RpcError::new("outcome_unknown", "上次写入没有留下结果，请重新读取文件确认")),
        }
    }
}

/// 用户登录 shell 的环境变量，每个执行器只取一次。
/// 之后的命令直接用这份环境、不再走登录 shell，这样 .bashrc 的输出不会混进每条命令的结果。
fn login_env() -> &'static HashMap<OsString, OsString> {
    static ENV: OnceLock<HashMap<OsString, OsString>> = OnceLock::new();
    ENV.get_or_init(|| {
        const MARK: &[u8] = b"__ORA_ENV__\0";
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        let out = Command::new(shell).args(["-lc", r"printf '__ORA_ENV__\0'; exec env -0"]).stdin(Stdio::null()).output();
        let out = out.map(|o| o.stdout).unwrap_or_default();
        let Some(at) = out.windows(MARK.len()).position(|w| w == MARK) else {
            return std::env::vars_os().collect();
        };
        out[at + MARK.len()..]
            .split(|b| *b == 0)
            .filter_map(|kv| {
                let eq = kv.iter().position(|b| *b == b'=')?;
                Some((OsStr::from_bytes(&kv[..eq]).into(), OsStr::from_bytes(&kv[eq + 1..]).into()))
            })
            .collect()
    })
}

fn check_sha(path: &str, text: &str, expected: &str) -> Result<(), RpcError> {
    if sha(text.as_bytes()) == expected {
        return Ok(());
    }
    Err(RpcError::new("file_changed", format!("{path} 在上次读取之后变化了，请重新读取")))
}

/// 同目录临时文件 → 刷盘 → 保留权限 → 改名替换；符号链接先解析到真实文件。
fn replace_file(path: &str, content: &str) -> Result<(), RpcError> {
    let fail = |e| io_err(path, e);
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
    let mode = std::fs::metadata(&real).map(|m| m.permissions().mode() & 0o7777).unwrap_or(0o644);
    let name = real.file_name().ok_or_else(|| RpcError::new("bad_params", path))?.to_string_lossy();
    let tmp = real.with_file_name(format!(".{name}.ora-{}", now_ms()));
    let written = (|| {
        let mut file = OpenOptions::new().create_new(true).write(true).open(&tmp)?;
        file.write_all(content.as_bytes())?;
        file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        file.sync_all()?;
        std::fs::rename(&tmp, &real)
    })();
    written.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        fail(e)
    })
}

/// 从 from 开始读；超过上限时跳过中间并写明跳过了多少。
fn tail(path: &Path, from: u64, max: u64) -> Result<(String, u64), RpcError> {
    let Ok(mut file) = File::open(path) else { return Ok((String::new(), 0)) };
    let size = file.metadata().map_err(internal)?.len();
    let from = from.min(size);
    let skip = (size - from).saturating_sub(max);
    file.seek(SeekFrom::Start(from + skip)).map_err(internal)?;
    let mut buf = Vec::new();
    file.take(size - from - skip).read_to_end(&mut buf).map_err(internal)?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    Ok((if skip > 0 { format!("[前面省略了 {skip} 字节]\n{text}") } else { text }, size))
}
