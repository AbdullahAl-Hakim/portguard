use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Ports,
    Docker,
    Projects,
}

#[derive(Debug, Clone, Default)]
pub struct MemInfo {
    pub ram_total: u64,
    pub ram_used: u64,
    pub swap_total: u64,
    pub swap_used: u64,
}

impl MemInfo {
    pub fn ram_percent(&self) -> f64 {
        if self.ram_total == 0 {
            return 0.0;
        }
        (self.ram_used as f64 / self.ram_total as f64) * 100.0
    }
}

#[derive(Debug, Clone)]
pub struct PortEntry {
    pub proto: String,
    pub port: u16,
    pub addr: String,
    pub pid: Option<i32>,
    pub process: String,
    pub ram_bytes: u64,
    pub cmdline: String,
}

#[derive(Debug, Clone)]
pub struct DockerContainer {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub ports: String,
}

#[derive(Debug, Clone)]
pub struct ServiceDef {
    pub name: String,
    pub cwd: PathBuf,
    pub command: String,
    pub port: Option<u16>,
    pub kind: String,
}

#[derive(Debug, Clone)]
pub struct ProjectGroup {
    pub name: String,
    pub root: PathBuf,
    pub services: Vec<ServiceDef>,
    pub expanded: bool,
}

pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;

    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.0} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

pub fn truncate_str(s: &str, max_chars: usize) -> String {
    if max_chars <= 1 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}
