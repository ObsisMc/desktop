//! A 与 B 之间的协议：4 字节大端长度 + 1 字节类型 + 载荷。原型只用 JSON 帧（类型 1）。
//! 这里不出现 SSH、MCP、Agent、会话的概念。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{self, Read, Write};

pub const PROTOCOL_VERSION: u32 = 1;
pub const FRAME_JSON: u8 = 1;
pub const MAX_FRAME: usize = 16 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub err: Option<RpcError>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcError {
    pub code: String,
    pub message: String,
}

impl RpcError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self { code: code.into(), message: message.into() }
    }
}

/// 把一个值编码成完整的一帧。
pub fn encode(value: &impl Serialize) -> Vec<u8> {
    let body = serde_json::to_vec(value).expect("protocol values are serializable");
    let mut out = Vec::with_capacity(body.len() + 5);
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.push(FRAME_JSON);
    out.extend_from_slice(&body);
    out
}

/// 阻塞读一帧；对端关闭时返回 None。
pub fn read_frame(input: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut head = [0u8; 5];
    match input.read_exact(&mut head) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = check_head(&head)?;
    let mut body = vec![0; len];
    input.read_exact(&mut body)?;
    Ok(Some(body))
}

/// 校验帧头，返回载荷长度。
pub fn check_head(head: &[u8; 5]) -> io::Result<usize> {
    let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
    if head[4] != FRAME_JSON || len > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "协议帧不合法"));
    }
    Ok(len)
}

pub fn write_frame(output: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    output.write_all(&encode(value))?;
    output.flush()
}

/// 一条命令的执行状态，也是 B 上 state.json 的内容。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpPhase {
    Starting,
    Running,
    Exited,
    Terminated,
    /// 监护进程不在了又没有留下结果（例如 B 重启）。
    Unknown,
    /// 写入类操作已完成。
    Done,
    Failed,
}

impl OpPhase {
    pub fn is_final(&self) -> bool {
        !matches!(self, Self::Starting | Self::Running)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcId {
    pub pid: i32,
    /// /proc/<pid>/stat 的启动时间，防止 PID 被重复使用后认错进程。
    pub start_time: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpState {
    pub phase: OpPhase,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub supervisor: Option<ProcId>,
    #[serde(default)]
    pub child: Option<ProcId>,
    #[serde(default)]
    pub boot_id: Option<String>,
    #[serde(default)]
    pub started_at_ms: u64,
    #[serde(default)]
    pub ended_at_ms: Option<u64>,
    /// 主命令结束后仍活着的子进程。
    #[serde(default)]
    pub leftover: Vec<i32>,
    /// 写入类操作的结果。
    #[serde(default)]
    pub receipt: Option<Value>,
}
