//! 由 ssh 启动：把提示文字交给 Ora，再把回答写到标准输出。自己不保存任何内容。
// 不要控制台，否则 Windows 上每次提示都会闪出一个黑窗口。标准输出由 ssh 传入，不受影响。
#![cfg_attr(windows, windows_subsystem = "windows")]
use std::io::{Read, Write};

#[cfg(unix)]
fn connect(address: &str) -> std::io::Result<impl Read + Write> {
    std::os::unix::net::UnixStream::connect(address)
}

/// 命名管道可以当普通文件打开。上一个提示刚处理完时，下一个实例可能还没就绪，稍等再试。
#[cfg(windows)]
fn connect(address: &str) -> std::io::Result<impl Read + Write> {
    let mut left = 20;
    loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(address) {
            Err(_) if left > 0 => left -= 1,
            other => return other,
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn main() {
    let ask = || -> std::io::Result<Vec<u8>> {
        let env = |name: &str| std::env::var(name).map_err(std::io::Error::other);
        let prompt = std::env::args_os().nth(1).unwrap_or_default();
        let address = env("ORA_ASKPASS_ADDR")?;
        let mut stream = connect(&address)?;
        let request = format!("{}\n{}", env("ORA_ASKPASS_TOKEN")?, prompt.to_string_lossy());
        stream.write_all(&[&(request.len() as u32).to_be_bytes(), request.as_bytes()].concat())?;
        let mut size = [0; 4];
        stream.read_exact(&mut size)?;
        let mut answer = vec![0; u32::from_be_bytes(size).min(16 * 1024) as usize];
        stream.read_exact(&mut answer)?;
        Ok(answer)
    };
    // 首字节 1 表示有回答，其余情况都当作取消。
    match ask() {
        Ok(answer) if answer.first() == Some(&1) => {
            let mut out = std::io::stdout();
            let _ = out.write_all(&answer[1..]).and_then(|()| out.write_all(b"\n"));
        }
        _ => std::process::exit(1),
    }
}
