//! 本机 HTTP MCP（streamable HTTP，无状态，单个 JSON 响应）。令牌决定会话，会话决定服务器。
use crate::tools::Host;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{Value, json};
use std::sync::Arc;

pub(crate) async fn serve(host: Arc<Host>, listener: tokio::net::TcpListener) {
    let app = Router::new()
        .route("/mcp", post(handle))
        .layer(DefaultBodyLimit::max(8 * 1024 * 1024))
        .with_state(host);
    let _ = axum::serve(listener, app).await;
}

async fn handle(State(host): State<Arc<Host>>, headers: HeaderMap, body: Bytes) -> Response {
    let text = |name| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
    };
    // 浏览器网页会带 Origin；DNS 重绑定会带别的 Host。
    if headers.contains_key(header::ORIGIN)
        || text(header::HOST) != format!("127.0.0.1:{}", host.port())
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(session) = text(header::AUTHORIZATION)
        .strip_prefix("Bearer ")
        .and_then(|t| host.session(t))
    else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Ok(message) = serde_json::from_slice::<Value>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let method = message["method"].as_str().unwrap_or("").to_owned();
    // 验证用：记下客户端在 _meta 里带了什么。
    host.log(json!({ "event": "mcp", "method": method, "tool": message["params"]["name"], "meta": message["params"]["_meta"],
        "client": message["params"]["clientInfo"], "agent": text(header::USER_AGENT), "rpc_id": message["id"] }));
    let Some(id) = message.get("id").filter(|id| !id.is_null()).cloned() else {
        return StatusCode::ACCEPTED.into_response();
    };
    let params = &message["params"];
    let result = match method.as_str() {
        "initialize" => {
            let info = host.describe(&session);
            json!({
                "protocolVersion": params["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "ora-remote", "version": env!("CARGO_PKG_VERSION") },
                "instructions": format!("本会话的项目在服务器 {} 的 {}，不在本机。读写项目文件和执行命令一律用 ora-remote 提供的工具；内置工具只操作本机。工具名必须与下面完全一致：{}。",
                    info.server, info.root, tool_names().join("、")),
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => {
            let meta = &params["_meta"];
            let call_id = ["claudecode/toolUseId", "callId"]
                .iter()
                .find_map(|k| meta[*k].as_str())
                .map(str::to_owned);
            let name = params["name"].as_str().unwrap_or("").to_owned();
            let args = if params["arguments"].is_null() {
                json!({})
            } else {
                params["arguments"].clone()
            };
            // 单独的任务：客户端中途断开时，操作仍按编号走完并留下记录。
            let run =
                tokio::spawn(async move { host.call_tool(session, &name, args, call_id).await });
            match run.await {
                Ok(r) => {
                    json!({ "content": [{ "type": "text", "text": r.text }], "isError": r.is_error })
                }
                Err(_) => {
                    json!({ "content": [{ "type": "text", "text": "远程工具内部错误" }], "isError": true })
                }
            }
        }
        _ => {
            return Json(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "method not found" } })).into_response();
        }
    };
    Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
}

/// 给 Agent 的说明用。有的 Agent 不把 MCP 工具名直接告诉模型，模型会猜；从定义里取，增删工具时不用另改说明。
pub fn tool_names() -> Vec<String> {
    tools()
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["name"].as_str().map(Into::into))
        .collect()
}

fn tools() -> Value {
    let s = |d: &str| json!({ "type": "string", "description": d });
    let n = |d: &str| json!({ "type": "integer", "description": d });
    let tool = |name: &str, read_only: bool, description: &str, props: Value, required: &[&str]| {
        json!({
            "name": name, "description": description,
            "inputSchema": { "type": "object", "properties": props, "required": required, "additionalProperties": false },
            "annotations": { "readOnlyHint": read_only, "destructiveHint": !read_only, "openWorldHint": false },
            // 让 Claude Code 始终加载，不推迟到工具搜索之后。
            "_meta": { "anthropic/alwaysLoad": true },
        })
    };
    let path = "服务器上的路径，绝对路径或相对项目目录";
    json!([
        tool(
            "remote_read",
            true,
            "读取服务器上的文本文件。修改文件前必须先读。",
            json!({ "path": s(path), "offset": n("从第几行开始，默认 1"), "limit": n("最多多少行，默认 2000") }),
            &["path"]
        ),
        tool(
            "remote_search",
            true,
            "在服务器上按内容（正则）或文件名（glob）搜索，遵守 .gitignore。",
            json!({ "mode": { "type": "string", "enum": ["content", "files"] }, "pattern": s("正则或 glob"), "path": s("搜索范围，默认项目目录") }),
            &["mode", "pattern"]
        ),
        tool(
            "remote_edit",
            false,
            "修改服务器上的文件：把唯一出现的 old_text 换成 new_text。",
            json!({ "path": s(path), "old_text": s("原文，必须只出现一次"), "new_text": s("新内容") }),
            &["path", "old_text", "new_text"]
        ),
        tool(
            "remote_write",
            false,
            "在服务器上新建文件，或整体覆盖已读过的文件。",
            json!({ "path": s(path), "content": s("完整内容") }),
            &["path", "content"]
        ),
        tool(
            "remote_exec",
            false,
            "在服务器上执行 shell 命令。45 秒内没结束会返回任务编号，用 remote_job 继续等。",
            json!({ "command": s("shell 命令"), "cwd": s("工作目录，默认项目目录"), "timeout_sec": n("最长运行秒数，默认 1800"),
                "background": { "type": "boolean", "description": "长期运行的服务设为 true，立即返回任务编号" } }),
            &["command"]
        ),
        tool(
            "remote_job",
            true,
            "等待并查看 remote_exec 启动的命令。",
            json!({ "job_id": s("任务编号"), "after": s("上次返回的 after，只取之后的新输出") }),
            &["job_id"]
        ),
        tool(
            "remote_stop",
            false,
            "终止 remote_exec 启动的命令和它留下的进程。",
            json!({ "job_id": s("任务编号") }),
            &["job_id"]
        ),
    ])
}
