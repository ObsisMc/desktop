//! 运行在 B 上的执行器。同一个程序有两种角色：
//! - `serve`：经标准输入输出响应请求，连接断开就退出；
//! - `supervise <操作目录>`：监护一条命令，与 SSH 连接无关。
mod files;
mod ops;
mod probe;
mod proc;
mod supervise;

use ora_remote_protocol::{PROTOCOL_VERSION, Request, Response, RpcError, read_frame, write_frame};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

type Reply = Result<Value, RpcError>;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("supervise") => supervise::run(std::path::Path::new(&args[2])),
        Some("serve") => serve(),
        // 引导脚本用它确认目录允许运行程序。
        Some("version") => println!("{PROTOCOL_VERSION}"),
        // 不登录也能单独运行，验证用。
        Some("probe") => {
            let dir = args.get(2).map_or_else(|| std::env::var("HOME").unwrap_or_default(), Clone::clone);
            println!("{}", json!({ "logout": probe::logout(), "lock": probe::lock(std::path::Path::new(&dir)) }));
        }
        _ => {
            eprintln!("用法：ora-remote-helper serve | supervise <dir> | probe [dir]");
            std::process::exit(2);
        }
    }
}

fn serve() {
    let started = Instant::now();
    let last_seen = Arc::new(AtomicU64::new(0));
    {
        // 90 秒没有收到任何请求（含心跳）就自己退出；监护进程不受影响。
        let last_seen = last_seen.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(5));
                if started.elapsed().as_secs() > last_seen.load(Ordering::Relaxed) + 90 {
                    std::process::exit(0);
                }
            }
        });
    }
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let store: Arc<OnceLock<ops::Store>> = Arc::new(OnceLock::new());
    let mut input = std::io::stdin().lock();
    while let Ok(Some(frame)) = read_frame(&mut input) {
        last_seen.store(started.elapsed().as_secs(), Ordering::Relaxed);
        let Ok(req) = serde_json::from_slice::<Request>(&frame) else { break };
        if req.method == "helper/shutdown" {
            break;
        }
        let (out, store) = (out.clone(), store.clone());
        // 每个请求一个线程，慢请求不会挡住其他会话和心跳。
        std::thread::spawn(move || {
            let result = handle(&req.method, req.params, &store);
            let response = match result {
                Ok(ok) => Response { id: req.id, ok: Some(ok), err: None },
                Err(err) => Response { id: req.id, ok: None, err: Some(err) },
            };
            let _ = write_frame(&mut *out.lock().unwrap(), &response);
        });
    }
    std::process::exit(0);
}

fn parse<T: DeserializeOwned>(params: Value) -> Result<T, RpcError> {
    serde_json::from_value(params).map_err(|e| RpcError::new("bad_params", e.to_string()))
}

fn handle(method: &str, params: Value, store: &OnceLock<ops::Store>) -> Reply {
    if method == "helper/hello" {
        let hello: ops::Hello = parse(params)?;
        let epoch = hello.epoch;
        let opened = ops::Store::open(hello)?;
        let _ = store.set(opened);
        return Ok(json!({
            "protocol": PROTOCOL_VERSION,
            "epoch": epoch,
            "pid": std::process::id(),
            "capabilities": ["fs", "search", "exec", "op"],
        }));
    }
    let store = store.get().ok_or_else(|| RpcError::new("no_hello", "尚未握手"))?;
    match method {
        "helper/ping" => Ok(json!({})),
        "env/info" => Ok(files::env_info()),
        "fs/stat" => files::stat(parse(params)?),
        "fs/list" => files::list(parse(params)?),
        "fs/read" => files::read(parse(params)?),
        "fs/search" => files::search(parse(params)?),
        "fs/apply_edit" => store.edit(parse(params)?),
        "fs/write" => store.write(parse(params)?),
        "exec/start" => store.start(parse(params)?),
        "exec/wait" => store.wait(parse(params)?),
        "exec/signal" => store.stop(parse(params)?),
        "op/status" => store.status(parse(params)?),
        "op/list" => store.list(),
        _ => Err(RpcError::new("unknown_method", method)),
    }
}
