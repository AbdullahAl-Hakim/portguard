use std::collections::HashSet;
use std::fs;
use std::process::Command;

use crate::types::PortEntry;

fn read_proc_rss(pid: i32) -> u64 {
    let Ok(status) = fs::read_to_string(format!("/proc/{pid}/status")) else {
        return 0;
    };
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kib: u64 = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            return kib.saturating_mul(1024);
        }
    }
    0
}

fn read_proc_cmdline(pid: i32) -> String {
    let Ok(bytes) = fs::read(format!("/proc/{pid}/cmdline")) else {
        return String::new();
    };
    let s = bytes
        .split(|&b| b == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).to_string())
        .collect::<Vec<_>>()
        .join(" ");
    s
}

fn parse_addr_port(raw: &str) -> Option<(String, u16)> {
    // Examples: "127.0.0.1:3000", "[::1]:5173", "*:8080", "0.0.0.0:8000"
    let idx = raw.rfind(':')?;
    let addr = raw[..idx].trim_matches(|c| c == '[' || c == ']').to_string();
    let port: u16 = raw[idx + 1..].parse().ok()?;
    Some((addr, port))
}

fn parse_users_col(users: &str) -> (String, Option<i32>) {
    // Example: users:(("node",pid=12345,fd=21))
    let proc_name = users
        .split('"')
        .nth(1)
        .unwrap_or("unknown")
        .to_string();

    let pid = users.find("pid=").and_then(|pos| {
        let after = &users[pos + 4..];
        let end = after
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(after.len());
        after[..end].parse::<i32>().ok()
    });

    (proc_name, pid)
}

pub fn list_active_ports() -> Vec<PortEntry> {
    let Ok(output) = Command::new("ss").args(["-tulpnH"]).output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut seen = HashSet::new();
    let mut entries = Vec::new();

    for line in stdout.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 5 {
            continue;
        }
        let proto = cols[0].to_ascii_uppercase();
        let state = cols[1];
        // For TCP, keep LISTEN only; for UDP, keep UNCONN/LISTEN
        if proto.starts_with("TCP") && state != "LISTEN" {
            continue;
        }

        let Some((addr, port)) = parse_addr_port(cols[4]) else {
            continue;
        };

        let users_col = cols.get(6).copied().unwrap_or("");
        let (process, pid) = if users_col.is_empty() {
            ("-".to_string(), None)
        } else {
            parse_users_col(users_col)
        };

        if !seen.insert((proto.clone(), port, pid)) {
            continue;
        }

        let (ram_bytes, cmdline) = match pid {
            Some(p) => (read_proc_rss(p), read_proc_cmdline(p)),
            None => (0, String::new()),
        };

        entries.push(PortEntry {
            proto,
            port,
            addr,
            pid,
            process,
            ram_bytes,
            cmdline,
        });
    }

    entries.sort_by(|a, b| a.port.cmp(&b.port).then_with(|| b.ram_bytes.cmp(&a.ram_bytes)));
    entries
}

pub fn kill_pid(pid: i32, force: bool) -> Result<(), String> {
    if pid <= 1 {
        return Err("Refusing to kill system PID <= 1".to_string());
    }
    let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
    let res = unsafe { libc::kill(pid, sig) };
    if res == 0 {
        Ok(())
    } else {
        let err = std::io::Error::last_os_error();
        Err(format!("Failed to signal PID {pid}: {err}"))
    }
}
