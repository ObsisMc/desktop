//! Completes `remote_*` tool calls reported by an agent, so they render as ordinary read, diff and
//! command cards. The agent reports a generic MCP call; Ora knows what actually ran.

use super::SERVICE;
use agent_client_protocol_schema::v1::SessionUpdate;
use ora_domain::SessionId;
use ora_remote_host::{Fact, FactStatus};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Mutex;

/// What earlier frames of a call revealed; later frames often omit it.
#[derive(Clone)]
struct Seen {
    tool: &'static str,
    input: Value,
}

#[derive(Default)]
pub(super) struct Cards {
    seen: Mutex<HashMap<(String, String), Seen>>,
}

const TOOLS: [&str; 7] = [
    "remote_read",
    "remote_search",
    "remote_edit",
    "remote_write",
    "remote_exec",
    "remote_job",
    "remote_stop",
];

/// Finds the remote tool a frame names. Agents spell it `mcp__ora-remote__remote_read` or put
/// server and tool in separate fields, so match the pair rather than one format.
fn tool_of(update: &Value) -> Option<&'static str> {
    let named = [
        &update["_meta"]["claudeCode"]["toolName"],
        &update["title"],
        &update["name"],
        &update["rawInput"]["tool"],
    ];
    let names: Vec<&str> = named.iter().filter_map(|value| value.as_str()).collect();
    let ours = names.iter().any(|name| name.contains("ora-remote"))
        || update["rawInput"]["server"] == "ora-remote";
    TOOLS
        .into_iter()
        .find(|tool| ours && names.iter().any(|name| name.ends_with(tool)))
}

/// Rewrites one frame in place. Frames of other tools are left untouched.
pub(crate) fn enrich_update(session_id: &SessionId, update: &mut SessionUpdate) {
    if !matches!(
        update,
        SessionUpdate::ToolCall(_) | SessionUpdate::ToolCallUpdate(_)
    ) {
        return;
    }
    let (Some(service), Ok(mut frame)) = (SERVICE.get(), serde_json::to_value(&*update)) else {
        return;
    };
    if std::env::var_os("ORA_REMOTE_TRACE").is_some() {
        trace(&service.directory, &frame);
    }
    let session = session_id.to_string();
    let Some(call_id) = frame["toolCallId"].as_str().map(str::to_owned) else {
        return;
    };
    let key = (session.clone(), call_id.clone());
    let seen = {
        let mut all = service.cards.seen.lock().unwrap();
        if let Some(tool) = tool_of(&frame) {
            all.entry(key.clone())
                .or_insert(Seen {
                    tool,
                    input: Value::Null,
                })
                .tool = tool;
        }
        let Some(seen) = all.get_mut(&key) else {
            return;
        };
        // Codex nests the arguments; Claude sends them directly and may start with `{}`.
        let raw = &frame["rawInput"];
        let input = if raw["arguments"].is_object() {
            &raw["arguments"]
        } else {
            raw
        };
        if input.as_object().is_some_and(|input| !input.is_empty()) {
            seen.input = input.clone();
        }
        seen.clone()
    };
    rewrite(
        &mut frame,
        &seen,
        service.host.fact(&session, &call_id).as_ref(),
    );
    if let Ok(rewritten) = serde_json::from_value(frame) {
        *update = rewritten;
    }
}

fn rewrite(frame: &mut Value, seen: &Seen, fact: Option<&Fact>) {
    let input = |name: &str| seen.input[name].as_str().map(str::to_owned);
    let (kind, title) = match seen.tool {
        "remote_read" => ("read", input("path")),
        "remote_search" => ("search", input("pattern")),
        "remote_edit" | "remote_write" => ("edit", input("path")),
        "remote_exec" => ("execute", input("command")),
        "remote_stop" => ("execute", fact.map(|fact| format!("终止：{}", fact.title))),
        _ => (
            "execute",
            fact.map(|fact| format!("继续等待：{}", fact.title)),
        ),
    };
    frame["kind"] = json!(kind);
    frame["title"] = json!(title.unwrap_or_else(|| seen.tool.into()));
    let Some(fact) = fact else {
        frame["_meta"]["ora/remote"] = json!({});
        // Nothing ran yet, so a provider's own result preview is not a result.
        return;
    };
    frame["_meta"]["ora/remote"] = json!({ "server": fact.server, "root": fact.root });
    if let Some(path) = &fact.path {
        frame["title"] = json!(path);
        frame["locations"] = json!([{ "path": path }]);
    }
    let finished = matches!(frame["status"].as_str(), Some("completed" | "failed"));
    if !finished {
        return;
    }
    if fact.status == FactStatus::Failed {
        frame["status"] = json!("failed");
    }
    frame["content"] = match &fact.diff {
        Some(diff) => {
            json!([{ "type": "diff", "path": diff.path, "oldText": diff.old, "newText": diff.new }])
        }
        // The bracketed prefix repeats the badge; the agent still sees it.
        None => {
            let text = fact
                .text
                .split_once("] ")
                .map_or(fact.text.as_str(), |(_, rest)| rest);
            json!([{ "type": "content", "content": { "type": "text", "text": text } }])
        }
    };
    frame.as_object_mut().map(|frame| frame.remove("rawOutput"));
}

/// Development aid: records frame shapes so adapter differences can be compared.
fn trace(directory: &std::path::Path, frame: &Value) {
    use std::io::Write;
    let path = directory.join("acp-trace.jsonl");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{frame}");
    }
}
