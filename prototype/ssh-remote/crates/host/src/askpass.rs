//! ssh 需要输入时会启动 ora-askpass；它连到这里取回答。
//! 每次连接一个独立的地址和令牌，同一份密码在一次连接里只给一次。
//! 地址在 Linux 上是 Unix socket，在 Windows 上是命名管道；两端都用长度前缀，因为管道不能只关闭一个方向。
use crate::conn::{Auth, Secret, ServerSpec};
use std::ffi::OsString;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// 一次连接里 ssh 问了什么，用来解释登录失败的原因。
#[derive(Default, Clone, Debug)]
pub struct Asked {
    pub secret_given: bool,
    pub secret_missing: bool,
    /// 尚未信任的主机指纹。
    pub unknown_host: Option<String>,
    /// 不认识的提示，原样保留给用户看。
    pub other: Option<String>,
}

pub struct Askpass {
    pub address: OsString,
    pub token: String,
    pub asked: Arc<Mutex<Asked>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Askpass {
    fn drop(&mut self) {
        self.task.abort();
        #[cfg(unix)]
        let _ = std::fs::remove_dir_all(std::path::Path::new(&self.address).parent().unwrap());
    }
}

struct Desk {
    spec: ServerSpec,
    secret: Option<Secret>,
    trust: Option<String>,
    token: String,
    asked: Arc<Mutex<Asked>>,
}

impl Desk {
    async fn serve<S: AsyncRead + AsyncWrite + Unpin>(&self, mut stream: S) -> std::io::Result<()> {
        let size = stream.read_u32().await? as usize;
        if size > 16 * 1024 {
            return Ok(());
        }
        let mut raw = vec![0; size];
        stream.read_exact(&mut raw).await?;
        let raw = String::from_utf8_lossy(&raw);
        let answer = match raw.split_once('\n') {
            Some((token, prompt)) if token == self.token => {
                answer(&self.spec, prompt, self.secret.as_ref(), self.trust.as_deref(), &mut self.asked.lock().unwrap())
            }
            _ => None,
        };
        let reply = match &answer {
            Some(answer) => [&[1], answer.expose().as_bytes()].concat(),
            None => vec![0],
        };
        stream.write_u32(reply.len() as u32).await?;
        stream.write_all(&reply).await?;
        stream.flush().await?;
        // 等对方读完再关：Windows 的管道一关，没读走的内容可能丢失。
        let _ = stream.read(&mut [0; 1]).await;
        Ok(())
    }

    async fn handle<S: AsyncRead + AsyncWrite + Unpin>(&self, stream: S) {
        let _ = tokio::time::timeout(Duration::from_secs(5), self.serve(stream)).await;
    }
}

pub fn start(spec: ServerSpec, secret: Option<Secret>, trust: Option<String>) -> std::io::Result<Askpass> {
    let token = uuid::Uuid::new_v4().simple().to_string();
    let asked = Arc::new(Mutex::new(Asked::default()));
    let desk = Desk { spec, secret, trust, token: token.clone(), asked: asked.clone() };
    let (address, task) = listen(desk)?;
    Ok(Askpass { address, token, asked, task })
}

#[cfg(unix)]
fn listen(desk: Desk) -> std::io::Result<(OsString, tokio::task::JoinHandle<()>)> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    // Unix socket 路径上限约 108 字节，数据目录可能更长，所以放在短的临时目录里，权限 0700。
    let dir = std::env::temp_dir().join(format!("ora-ask-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]));
    std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let sock = dir.join("s");
    let listener = tokio::net::UnixListener::bind(&sock)?;
    std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600))?;
    let task = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            desk.handle(stream).await;
        }
    });
    Ok((sock.into(), task))
}

#[cfg(windows)]
fn listen(desk: Desk) -> std::io::Result<(OsString, tokio::task::JoinHandle<()>)> {
    use tokio::net::windows::named_pipe::ServerOptions;
    // 名称随机且只接受本机连接；管道的默认权限只让当前用户和管理员写入，写不进令牌就得不到回答。
    let name = format!(r"\\.\pipe\ora-ask-{}", uuid::Uuid::new_v4().simple());
    let mut pipe = ServerOptions::new().first_pipe_instance(true).create(&name)?;
    let task = tokio::spawn({
        let name = name.clone();
        async move {
            while pipe.connect().await.is_ok() {
                // 先备好下一个实例再处理这一个，否则 ssh 紧接着的提示会连不上。
                let Ok(next) = ServerOptions::new().create(&name) else { return };
                desk.handle(std::mem::replace(&mut pipe, next)).await;
            }
        }
    });
    Ok((name.into(), task))
}

/// 只自动回答认识的提示，其余一律不答。
fn answer(spec: &ServerSpec, prompt: &str, secret: Option<&Secret>, trust: Option<&str>, asked: &mut Asked) -> Option<Secret> {
    if prompt.contains("(yes/no") {
        let fingerprint = prompt.split_whitespace().find(|w| w.starts_with("SHA256:")).map(|w| w.trim_end_matches('.').to_owned());
        if fingerprint.is_some() && fingerprint.as_deref() == trust {
            return Some(Secret::new("yes".into()));
        }
        asked.unknown_host = fingerprint.or_else(|| Some(prompt.trim().into()));
        return None;
    }
    let lower = prompt.to_lowercase();
    let expected = match &spec.auth {
        Auth::Password => lower.trim_end().ends_with("password:") && !lower.contains("new password"),
        Auth::Key { path } => {
            lower.starts_with("enter passphrase for")
                && path.as_ref().is_none_or(|p| {
                    // OpenSSH 的提示只写路径的前 100 字节（"%.100s"）。
                    // Windows 上 ssh 可能改写斜杠方向，统一后再比。
                    let same = |text: &str| text.replace('\\', "/").into_bytes();
                    let full = same(&p.to_string_lossy());
                    let shown = &full[..full.len().min(100)];
                    prompt.split('\'').nth(1).is_some_and(|quoted| same(quoted) == shown)
                })
        }
    };
    if !expected {
        asked.other = Some(prompt.trim().into());
        return None;
    }
    match secret {
        Some(secret) if !asked.secret_given => {
            asked.secret_given = true;
            Some(secret.clone())
        }
        _ => {
            asked.secret_missing = true;
            None
        }
    }
}
