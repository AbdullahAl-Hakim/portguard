pub mod docker;
pub mod ports;

use std::fs;
use std::process::Command;

use crate::types::MemInfo;

pub fn read_mem_info() -> MemInfo {
    let Ok(content) = fs::read_to_string("/proc/meminfo") else {
        return MemInfo::default();
    };
    let mut mem_total = 0u64;
    let mut mem_avail = 0u64;
    let mut swap_total = 0u64;
    let mut swap_free = 0u64;

    for line in content.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else { continue };
        let val_kib: u64 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        let val = val_kib.saturating_mul(1024);
        match key {
            "MemTotal:" => mem_total = val,
            "MemAvailable:" => mem_avail = val,
            "SwapTotal:" => swap_total = val,
            "SwapFree:" => swap_free = val,
            _ => {}
        }
    }

    MemInfo {
        ram_total: mem_total,
        ram_used: mem_total.saturating_sub(mem_avail),
        swap_total,
        swap_used: swap_total.saturating_sub(swap_free),
    }
}

pub fn open_url(port: u16) -> Result<(), String> {
    let url = format!("http://localhost:{port}");
    Command::new("xdg-open")
        .arg(&url)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to open {url}: {e}"))
}
