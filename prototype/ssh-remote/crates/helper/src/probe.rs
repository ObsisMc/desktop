//! 只读探测，不改服务器设置：登出时会不会清理进程、一个目录上的文件锁靠不靠得住。
use serde_json::{Value, json};
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::{Command, Stdio};

pub fn flock(file: &File, how: i32) -> std::io::Result<()> {
    // SAFETY: fd 有效；文件关闭时自动解锁。
    if unsafe { libc::flock(file.as_raw_fd(), how) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

/// systemd-logind 的设置普通账号也能读。读不到时返回 null，表示不知道，不当作"不会清理"。
pub fn logout() -> Value {
    let cgroup = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    let in_session = cgroup.lines().any(|l| l.rsplit('/').next().is_some_and(|u| u.starts_with("session-") && u.ends_with(".scope")));
    let out = Command::new("busctl")
        .args(["get-property", "org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager"])
        .args(["KillUserProcesses", "KillOnlyUsers", "KillExcludeUsers"])
        .stdin(Stdio::null()).stderr(Stdio::null()).output();
    let user = format!("\"{}\"", std::env::var("USER").unwrap_or_default());
    let kills = out.ok().filter(|o| o.status.success()).and_then(|o| {
        let text = String::from_utf8_lossy(&o.stdout).into_owned();
        let lines: Vec<&str> = text.lines().collect();
        let [enabled, only, exclude] = lines[..] else { return None };
        Some(enabled == "b true" && (only == "as 0" || only.contains(&user)) && !exclude.contains(&user))
    });
    json!({ "in_session": in_session, "setting": kills, "kills": kills.map(|k| k && in_session) })
}

/// 锁的可靠范围：unsupported 加不上或挡不住；this_machine 只在这台机器内有效；unknown 说不准；shared 跨机器有效；local 本地磁盘。
pub fn lock(dir: &Path) -> Value {
    let real = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.into());
    let mounts = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let mut best = (0, String::new(), String::new());
    for line in mounts.lines() {
        let Some((left, right)) = line.split_once(" - ") else { continue };
        let point = left.split(' ').nth(4).unwrap_or("").replace("\\040", " ");
        let mut right = right.splitn(3, ' ');
        let (kind, _, options) = (right.next().unwrap_or(""), right.next(), right.next().unwrap_or(""));
        if real.starts_with(&point) && point.len() >= best.0 {
            best = (point.len(), kind.to_owned(), options.to_owned());
        }
    }
    let (_, kind, options) = best;
    let has = |o: &str| options.split(',').any(|x| x == o);
    // 同一个文件打开两次，第二次必须加不上锁。
    let path = real.join(format!(".ora-lock-probe-{}", std::process::id()));
    let open = || OpenOptions::new().create(true).truncate(false).write(true).open(&path);
    let error = (|| {
        let (a, b) = (open()?, open()?);
        flock(&a, libc::LOCK_EX | libc::LOCK_NB)?;
        match flock(&b, libc::LOCK_EX | libc::LOCK_NB) {
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e),
            Ok(()) => return Err(std::io::Error::other("第二把锁没有被挡住")),
        }
        drop(a);
        flock(&b, libc::LOCK_EX | libc::LOCK_NB)
    })()
    .err();
    let _ = std::fs::remove_file(&path);
    let scope = match kind.as_str() {
        _ if error.is_some() => "unsupported",
        "nfs" | "nfs4" if has("nolock") || has("local_lock=flock") || has("local_lock=all") => "this_machine",
        "cifs" | "smb3" if has("nobrl") => "this_machine",
        "lustre" if has("localflock") => "this_machine",
        "nfs" | "nfs4" | "cifs" | "smb3" | "ceph" | "lustre" | "gfs2" | "ocfs2" => "shared",
        k if k.starts_with("fuse") || k == "9p" || k == "afs" => "unknown",
        _ => "local",
    };
    json!({ "fs": kind, "options": options, "scope": scope, "error": error.map(|e| e.to_string()) })
}
