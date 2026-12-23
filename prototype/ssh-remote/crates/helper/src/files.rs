//! 只读文件操作和搜索。
use crate::Reply;
use ora_remote_protocol::RpcError;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::{Duration, Instant};

const MAX_FILE: u64 = 10 * 1024 * 1024;

pub fn io_err(path: &str, e: std::io::Error) -> RpcError {
    use std::io::ErrorKind::*;
    let code = match e.kind() {
        NotFound => "not_found",
        PermissionDenied => "permission_denied",
        StorageFull => "disk_full",
        _ => "io",
    };
    RpcError::new(code, format!("{path}：{e}"))
}

pub fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// 读整个文本文件；太大或不是 UTF-8 时明确报错，不返回看似完整的内容。
pub fn load_text(path: &str) -> Result<String, RpcError> {
    let meta = std::fs::metadata(path).map_err(|e| io_err(path, e))?;
    if meta.is_dir() {
        return Err(RpcError::new("is_directory", format!("{path} 是目录")));
    }
    if meta.len() > MAX_FILE {
        return Err(RpcError::new("too_large", format!("{path} 有 {} 字节，超过 10 MiB", meta.len())));
    }
    let bytes = std::fs::read(path).map_err(|e| io_err(path, e))?;
    String::from_utf8(bytes).map_err(|_| RpcError::new("not_text", format!("{path} 不是 UTF-8 文本")))
}

pub fn env_info() -> Value {
    let uts = |f: &str| std::fs::read_to_string(f).unwrap_or_default().trim().to_owned();
    let os = std::fs::read_to_string("/etc/os-release")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_owned()));
    json!({
        "os": os, "arch": std::env::consts::ARCH, "hostname": uts("/proc/sys/kernel/hostname"),
        "home": std::env::var("HOME").ok(), "shell": std::env::var("SHELL").ok(),
        "user": std::env::var("USER").ok(), "logout": crate::probe::logout(),
    })
}

#[derive(Deserialize)]
pub struct PathParam {
    path: String,
}

pub fn stat(p: PathParam) -> Reply {
    let meta = std::fs::metadata(&p.path).map_err(|e| io_err(&p.path, e))?;
    let real = std::fs::canonicalize(&p.path).map_err(|e| io_err(&p.path, e))?;
    let c = std::ffi::CString::new(p.path.as_bytes()).map_err(|_| RpcError::new("bad_params", "路径含 NUL"))?;
    // SAFETY: c 是有效的 C 字符串。
    let writable = unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0;
    Ok(json!({ "dir": meta.is_dir(), "size": meta.len(), "path": real, "writable": writable }))
}

pub fn list(p: PathParam) -> Reply {
    let mut entries: Vec<(bool, String)> = std::fs::read_dir(&p.path)
        .map_err(|e| io_err(&p.path, e))?
        .filter_map(Result::ok)
        .map(|e| (e.path().is_dir(), e.file_name().to_string_lossy().into_owned()))
        .collect();
    entries.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let truncated = entries.len() > 1000;
    entries.truncate(1000);
    let entries: Vec<Value> = entries.into_iter().map(|(dir, name)| json!({ "dir": dir, "name": name })).collect();
    Ok(json!({ "path": p.path, "entries": entries, "truncated": truncated }))
}

#[derive(Deserialize)]
pub struct ReadParam {
    path: String,
    offset: usize,
    limit: usize,
    max_bytes: usize,
}

pub fn read(p: ReadParam) -> Reply {
    let text = load_text(&p.path)?;
    let total = text.lines().count();
    let (mut out, mut end) = (String::new(), p.offset.saturating_sub(1));
    for line in text.lines().skip(end).take(p.limit) {
        if !out.is_empty() && out.len() + line.len() > p.max_bytes {
            break;
        }
        out.push_str(line);
        out.push('\n');
        end += 1;
    }
    Ok(json!({ "text": out, "sha": sha(text.as_bytes()), "total_lines": total, "end_line": end, "truncated": end < total }))
}

#[derive(Deserialize)]
pub struct SearchParam {
    root: String,
    mode: String,
    pattern: String,
    max: usize,
}

pub fn search(p: SearchParam) -> Reply {
    std::fs::metadata(&p.root).map_err(|e| io_err(&p.root, e))?;
    let bad = |e: String| RpcError::new("bad_pattern", e);
    let by_name = p.mode == "files";
    let glob = globset::GlobBuilder::new(&p.pattern).build().map_err(|e| bad(e.to_string()));
    let regex = regex::Regex::new(&p.pattern).map_err(|e| bad(e.to_string()));
    let (glob, regex) = if by_name { (Some(glob?.compile_matcher()), None) } else { (None, Some(regex?)) };
    let deadline = Instant::now() + Duration::from_secs(20);
    let root = Path::new(&p.root);
    let (mut hits, mut truncated) = (Vec::new(), false);
    // 遵守 .gitignore；隐藏文件可搜，但跳过 .git。
    let walk = ignore::WalkBuilder::new(root).hidden(false).filter_entry(|e| e.file_name() != ".git").build();
    'walk: for entry in walk.filter_map(Result::ok).filter(|e| e.file_type().is_some_and(|t| t.is_file())) {
        if Instant::now() > deadline {
            truncated = true;
            break;
        }
        let rel = entry.path().strip_prefix(root).ok().filter(|r| !r.as_os_str().is_empty()).unwrap_or(entry.path());
        let shown = rel.to_string_lossy().into_owned();
        if let Some(glob) = &glob {
            if glob.is_match(rel) || rel.file_name().is_some_and(|n| glob.is_match(n)) {
                hits.push(shown);
            }
        } else if let Some(regex) = &regex
            && entry.metadata().is_ok_and(|m| m.len() < 2 * 1024 * 1024)
            && let Ok(text) = std::fs::read_to_string(entry.path())
        {
            for (i, line) in text.lines().enumerate().filter(|(_, l)| regex.is_match(l)) {
                if hits.len() >= p.max {
                    truncated = true;
                    break 'walk;
                }
                let line: String = line.chars().take(300).collect();
                hits.push(format!("{shown}:{}: {line}", i + 1));
            }
        }
        if hits.len() >= p.max {
            truncated = true;
            break;
        }
    }
    Ok(json!({ "hits": hits, "truncated": truncated }))
}
