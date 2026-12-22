//! Ora 本机端：一台服务器一条 ssh 连接，会话经本机 HTTP MCP 使用它。
//! 依赖方向：mcp → tools → conn → protocol。conn 不知道 MCP 和 Agent。
pub mod askpass;
pub mod conn;
pub mod mcp;
pub mod tools;

pub use conn::{Auth, ConnError, ConnState, Connection, Secret, ServerSpec, Step};
pub use mcp::tool_names;
pub use tools::{Diff, Endpoint, Fact, FactStatus, Host, HostConfig, SessionInfo};

/// 追加一行带时间的诊断日志。调用方保证内容不含密码、令牌、文件内容和命令输出。
pub(crate) fn log_line(path: &std::path::Path, value: serde_json::Value) {
    use std::io::Write;
    let ms = std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .map_or(0, |d| d.as_millis() as u64);
    let mut line = value;
    line["t"] = ms.into();
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}
