//! 命令行入口：按配置连接服务器、开会话，把地址和令牌写进 0600 文件，然后一直运行。
use ora_remote_host::conn::ConnEnv;
use ora_remote_host::{Host, HostConfig, Secret, ServerSpec};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Deserialize)]
struct Config {
    data_dir: PathBuf,
    askpass: PathBuf,
    helpers: std::collections::HashMap<String, PathBuf>,
    servers: Vec<Server>,
    sessions: Vec<SessionConfig>,
    endpoints: PathBuf,
}
#[derive(Deserialize)]
struct Server {
    #[serde(flatten)]
    spec: ServerSpec,
    /// 密码只从文件读，不出现在命令参数里。
    password_file: Option<PathBuf>,
    /// 自动接受首次出现的指纹；只用于自动化脚本。
    #[serde(default)]
    trust_first: bool,
}
#[derive(Deserialize)]
struct SessionConfig {
    key: String,
    server: String,
    root: String,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("用法：ora-ssh-demo <config.json>")?;
    let config: Config = serde_json::from_slice(&std::fs::read(path)?)?;
    let host = Host::start(HostConfig {
        env: ConnEnv {
            data_dir: config.data_dir,
            askpass: config.askpass,
            helpers: config.helpers,
            ssh_program: "ssh".into(),
            ssh_config: Some(if cfg!(windows) { "NUL" } else { "/dev/null" }.into()),
        },
        // 验证"连不上时会怎样"用得着短一点的等待。
        call_budget: Duration::from_secs(std::env::var("ORA_CALL_BUDGET").ok().and_then(|v| v.parse().ok()).unwrap_or(45)),
    })
    .await?;
    for server in &config.servers {
        let secret = server.password_file.as_ref().map(std::fs::read_to_string).transpose()?;
        let secret = secret.map(|s| Secret::new(s.trim_end().into()));
        let mut result = host.connect(&server.spec, secret.clone(), None).await;
        if let Err(e) = &result
            && server.trust_first
            && e.fingerprint.is_some()
        {
            result = host.connect(&server.spec, secret, e.fingerprint.clone()).await;
        }
        match result {
            Ok(live) => println!("{}：已连接，{}，{}", server.spec.name, live.env["os"].as_str().unwrap_or("?"),
                if live.uploaded { "刚上传执行器" } else { "执行器已存在" }),
            Err(e) => println!("{}：{:?} 失败：{}", server.spec.name, e.step, e.message),
        }
    }
    let mut endpoints = BTreeMap::new();
    for s in &config.sessions {
        let server = config.servers.iter().find(|c| c.spec.id == s.server).ok_or("会话引用了不存在的服务器")?;
        endpoints.insert(&s.key, host.open_session(&s.key, &server.spec, &s.root));
    }
    let mut options = std::fs::OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.create(true).truncate(true).write(true).open(&config.endpoints)?;
    serde_json::to_writer(&mut file, &json!(endpoints))?;
    println!("就绪");
    tokio::signal::ctrl_c().await?;
    Ok(())
}
