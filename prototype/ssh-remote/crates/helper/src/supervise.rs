//! 监护进程：每条命令一个，脱离 SSH 会话，负责运行、计时、终止和记录结果。
use crate::ops::{CommandSpec, now_ms, read_json, write_json};
use crate::proc;
use ora_remote_protocol::{OpPhase, OpState};
use std::fs::File;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// 系统要求退出：登出时清理进程的服务器，或关机。
static ASKED: AtomicBool = AtomicBool::new(false);

extern "C" fn asked(_: i32) {
    ASKED.store(true, Ordering::Relaxed);
}

pub fn run(dir: &Path) {
    // 不接信号的话，监护进程会和命令同时死，留不下结果；接住后先记下原因再退出。
    // SAFETY: 处理函数只写一个原子变量。
    for signal in [libc::SIGTERM, libc::SIGHUP] {
        unsafe { libc::signal(signal, asked as extern "C" fn(i32) as libc::sighandler_t) };
    }
    let state_path = dir.join("state.json");
    let mut state: OpState = read_json(&state_path).expect("state.json");
    let spec: CommandSpec = read_json(&dir.join("spec.json")).expect("spec.json");
    // 收养命令留下的孤儿进程。
    // SAFETY: 只设置本进程属性。
    unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) };
    state.supervisor = proc::identify(std::process::id() as i32);
    state.boot_id = Some(proc::boot_id());
    state.started_at_ms = now_ms();

    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    let log = |name: &str| File::create(dir.join(name)).expect("log file");
    let spawned = Command::new(shell)
        .args(["-c", &spec.command])
        .current_dir(&spec.cwd)
        .env("ORA_REMOTE_OP", dir.file_name().unwrap())
        .stdin(Stdio::null())
        .stdout(log("stdout.log"))
        .stderr(log("stderr.log"))
        .process_group(0)
        .spawn();
    let main_pid = match spawned {
        Ok(child) => child.id() as i32,
        Err(e) => {
            state.phase = OpPhase::Failed;
            state.reason = Some(format!("无法启动命令：{e}"));
            state.ended_at_ms = Some(now_ms());
            return write_json(&state_path, &state).unwrap();
        }
    };
    state.phase = OpPhase::Running;
    state.child = proc::identify(main_pid);
    write_json(&state_path, &state).unwrap();

    let me = std::process::id() as i32;
    let deadline = spec.timeout_sec.map(|s| Instant::now() + Duration::from_secs(s));
    let mut stopping: Option<(Instant, &str)> = None;
    let mut step = 0;
    loop {
        // 放在回收之前：命令可能和监护进程同时收到信号，先认出原因，才不会记成它自己退出。
        if stopping.is_none() && ASKED.load(Ordering::Relaxed) {
            stopping = Some((Instant::now(), "system"));
        }
        // 回收所有子进程，包括被收养的；主命令的退出状态单独记下。
        loop {
            let mut status = 0;
            // SAFETY: status 是有效的输出指针。
            let pid = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) };
            if pid <= 0 {
                break;
            }
            if pid == main_pid {
                let killed = libc::WIFSIGNALED(status);
                state.exit_code =
                    Some(if killed { 128 + libc::WTERMSIG(status) } else { libc::WEXITSTATUS(status) });
                state.phase = if stopping.is_some() { OpPhase::Terminated } else { OpPhase::Exited };
                state.reason = stopping.map(|(_, why)| why.into());
                state.ended_at_ms = Some(now_ms());
                state.leftover = proc::descendants(me);
                write_json(&state_path, &state).unwrap();
            }
        }
        let alive = proc::descendants(me);
        if state.phase.is_final() && alive != state.leftover {
            state.leftover = alive.clone();
            write_json(&state_path, &state).unwrap();
        }
        if state.phase.is_final() && alive.is_empty() {
            return;
        }
        if stopping.is_none() {
            if dir.join("stop").exists() {
                stopping = Some((Instant::now(), "stopped"));
            } else if !state.phase.is_final() && deadline.is_some_and(|d| Instant::now() > d) {
                stopping = Some((Instant::now(), "timeout"));
            }
        }
        // 先中断，1 秒后终止，再过 5 秒强制结束；范围是全部后代。
        if let Some((since, _)) = stopping {
            let due = [(0, libc::SIGINT), (1, libc::SIGTERM), (6, libc::SIGKILL)];
            if step < due.len() && since.elapsed().as_secs() >= due[step].0 {
                // SAFETY: 只向本进程的后代和命令的进程组发信号。
                unsafe {
                    if !state.phase.is_final() {
                        libc::kill(-main_pid, due[step].1);
                    }
                    alive.iter().for_each(|pid| {
                        libc::kill(*pid, due[step].1);
                    });
                }
                step += 1;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
