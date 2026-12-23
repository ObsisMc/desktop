//! /proc 上的小工具：进程身份、后代、按环境变量标记查找残留。
use ora_remote_protocol::ProcId;
use std::collections::HashMap;

/// 返回 (状态字符, 父进程, 启动时间)。
fn stat(pid: i32) -> Option<(char, i32, u64)> {
    let raw = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // 进程名可能含空格和括号，从最后一个右括号之后开始解析。
    let rest: Vec<&str> = raw.rsplit_once(')')?.1.split_whitespace().collect();
    Some((rest.first()?.chars().next()?, rest.get(1)?.parse().ok()?, rest.get(19)?.parse().ok()?))
}

pub fn identify(pid: i32) -> Option<ProcId> {
    stat(pid).map(|(_, _, start_time)| ProcId { pid, start_time })
}

pub fn alive(id: &ProcId) -> bool {
    stat(id.pid).is_some_and(|(state, _, start)| state != 'Z' && start == id.start_time)
}

pub fn boot_id() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default().trim().to_owned()
}

fn pids() -> impl Iterator<Item = i32> {
    std::fs::read_dir("/proc").into_iter().flatten().filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
}

/// root 的全部存活后代，不含 root 和僵尸。
pub fn descendants(root: i32) -> Vec<i32> {
    let mut children: HashMap<i32, Vec<(i32, char)>> = HashMap::new();
    for pid in pids() {
        if let Some((state, ppid, _)) = stat(pid) {
            children.entry(ppid).or_default().push((pid, state));
        }
    }
    let (mut out, mut todo) = (Vec::new(), vec![root]);
    while let Some(pid) = todo.pop() {
        for (child, state) in children.remove(&pid).unwrap_or_default() {
            todo.push(child);
            if state != 'Z' {
                out.push(child);
            }
        }
    }
    out
}

/// 带有本操作标记的进程；监护进程意外死亡后靠它找残留。
pub fn marked(op: &str) -> Vec<i32> {
    let mark = format!("ORA_REMOTE_OP={op}");
    pids()
        .filter(|pid| {
            std::fs::read(format!("/proc/{pid}/environ"))
                .is_ok_and(|env| env.split(|b| *b == 0).any(|kv| kv == mark.as_bytes()))
        })
        .collect()
}
