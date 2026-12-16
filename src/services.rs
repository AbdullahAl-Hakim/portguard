use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::types::{ProjectGroup, ServiceDef};

const MAX_LOG_LINES: usize = 150;

pub struct RunningService {
    pub pid: i32,
    pub child: Child,
    pub logs: Arc<Mutex<VecDeque<String>>>,
    pub detected_port: Arc<Mutex<Option<u16>>>,
}

pub struct ProjectManager {
    pub projects: Vec<ProjectGroup>,
    /// Keyed by "project_name::service_name"
    pub running: HashMap<String, RunningService>,
    /// Combined per-project logs keyed by project_name
    pub project_logs: HashMap<String, Arc<Mutex<VecDeque<String>>>>,
    pub config_path: PathBuf,
}

impl ProjectManager {
    pub fn load_or_discover(home: &Path) -> Self {
        let config_path = home.join(".config/portguard/projects.toml");
        let projects = if config_path.exists() {
            parse_projects_toml(&config_path)
        } else {
            let discovered = discover_projects(home);
            let _ = save_projects_toml(&config_path, &discovered);
            discovered
        };

        Self {
            projects,
            running: HashMap::new(),
            project_logs: HashMap::new(),
            config_path,
        }
    }

    pub fn rediscover(&mut self, home: &Path) -> usize {
        let discovered = discover_projects(home);
        let existing_roots: HashSet<PathBuf> =
            self.projects.iter().map(|p| p.root.clone()).collect();
        let mut added = 0;
        for proj in discovered {
            if !existing_roots.contains(&proj.root) {
                self.projects.push(proj);
                added += 1;
            }
        }
        self.projects
            .sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
        let _ = save_projects_toml(&self.config_path, &self.projects);
        added
    }

    pub fn service_key(project: &str, service: &str) -> String {
        format!("{project}::{service}")
    }

    pub fn is_running(&self, project: &str, service: &str) -> Option<i32> {
        self.running
            .get(&Self::service_key(project, service))
            .map(|r| r.pid)
    }

    pub fn active_port(&self, project: &str, service: &str, fallback: Option<u16>) -> Option<u16> {
        if let Some(rs) = self.running.get(&Self::service_key(project, service)) {
            if let Ok(guard) = rs.detected_port.lock() {
                if let Some(p) = *guard {
                    return Some(p);
                }
            }
        }
        fallback
    }

    pub fn running_count(&self, project_idx: usize) -> usize {
        let Some(proj) = self.projects.get(project_idx) else {
            return 0;
        };
        proj.services
            .iter()
            .filter(|s| self.is_running(&proj.name, &s.name).is_some())
            .count()
    }

    pub fn poll_children(&mut self) {
        let keys: Vec<String> = self.running.keys().cloned().collect();
        for key in keys {
            let exited = if let Some(rs) = self.running.get_mut(&key) {
                matches!(rs.child.try_wait(), Ok(Some(_)))
            } else {
                false
            };
            if exited {
                self.running.remove(&key);
            }
        }
    }

    pub fn start_service(&mut self, proj_idx: usize, svc_idx: usize) -> Result<String, String> {
        let proj = self
            .projects
            .get(proj_idx)
            .ok_or_else(|| "Invalid project".to_string())?;
        let proj_name = proj.name.clone();
        let svc = proj
            .services
            .get(svc_idx)
            .ok_or_else(|| "Invalid service".to_string())?
            .clone();

        let key = Self::service_key(&proj_name, &svc.name);
        if self.running.contains_key(&key) {
            return Err(format!("{}/{} is already running", proj_name, svc.name));
        }
        if !svc.cwd.exists() {
            return Err(format!("Directory not found: {}", svc.cwd.display()));
        }

        let mut cmd = Command::new("sh");
        cmd.args(["-c", &svc.command])
            .current_dir(&svc.cwd)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to start {}/{}: {e}", proj_name, svc.name))?;
        let pid = child.id() as i32;

        let svc_logs = Arc::new(Mutex::new(VecDeque::with_capacity(MAX_LOG_LINES)));
        let detected_port = Arc::new(Mutex::new(None));
        let proj_logs = self
            .project_logs
            .entry(proj_name.clone())
            .or_insert_with(|| Arc::new(Mutex::new(VecDeque::with_capacity(MAX_LOG_LINES))))
            .clone();

        let banner = format!(">>> Started [{}] (PID {pid}): {}", svc.name, svc.command);
        push_log(&svc_logs, banner.clone());
        push_log(&proj_logs, banner);

        if let Some(stdout) = child.stdout.take() {
            let sl = Arc::clone(&svc_logs);
            let pl = Arc::clone(&proj_logs);
            let dp = Arc::clone(&detected_port);
            let tag = svc.name.clone();
            thread::spawn(move || {
                let reader = BufReader::new(stdout);
                for raw in reader.lines().map_while(Result::ok) {
                    let line = strip_ansi(&raw);
                    if let Some(port) = extract_port_from_log(&line) {
                        if let Ok(mut g) = dp.lock() {
                            *g = Some(port);
                        }
                    }
                    push_log(&sl, line.clone());
                    push_log(&pl, format!("[{tag}] {line}"));
                }
            });
        }

        if let Some(stderr) = child.stderr.take() {
            let sl = Arc::clone(&svc_logs);
            let pl = Arc::clone(&proj_logs);
            let dp = Arc::clone(&detected_port);
            let tag = svc.name.clone();
            thread::spawn(move || {
                let reader = BufReader::new(stderr);
                for raw in reader.lines().map_while(Result::ok) {
                    let line = strip_ansi(&raw);
                    if let Some(port) = extract_port_from_log(&line) {
                        if let Ok(mut g) = dp.lock() {
                            *g = Some(port);
                        }
                    }
                    push_log(&sl, line.clone());
                    push_log(&pl, format!("[{tag}] {line}"));
                }
            });
        }

        self.running.insert(
            key,
            RunningService {
                pid,
                child,
                logs: svc_logs,
                detected_port,
            },
        );

        Ok(format!("Started {}/{} (PID {pid})", proj_name, svc.name))
    }

    pub fn start_project_all(&mut self, proj_idx: usize) -> String {
        let Some(proj) = self.projects.get(proj_idx) else {
            return "Invalid project".to_string();
        };
        let proj_name = proj.name.clone();
        let count = proj.services.len();
        let mut started = 0;
        let mut skipped = 0;

        for svc_idx in 0..count {
            match self.start_service(proj_idx, svc_idx) {
                Ok(_) => started += 1,
                Err(_) => skipped += 1,
            }
        }
        format!("Project '{proj_name}': started {started} service(s) ({skipped} skipped/running)")
    }

    pub fn stop_service(&mut self, proj_idx: usize, svc_idx: usize) -> Result<String, String> {
        let proj = self
            .projects
            .get(proj_idx)
            .ok_or_else(|| "Invalid project".to_string())?;
        let svc = proj
            .services
            .get(svc_idx)
            .ok_or_else(|| "Invalid service".to_string())?;
        let key = Self::service_key(&proj.name, &svc.name);

        let Some(mut rs) = self.running.remove(&key) else {
            return Err(format!("{}/{} is not running", proj.name, svc.name));
        };
        terminate_child(&mut rs);
        Ok(format!("Stopped {}/{} (PID {})", proj.name, svc.name, rs.pid))
    }

    pub fn stop_project_all(&mut self, proj_idx: usize) -> String {
        let Some(proj) = self.projects.get(proj_idx) else {
            return "Invalid project".to_string();
        };
        let proj_name = proj.name.clone();
        let count = proj.services.len();
        let mut stopped = 0;

        for svc_idx in 0..count {
            if self.stop_service(proj_idx, svc_idx).is_ok() {
                stopped += 1;
            }
        }
        format!("Project '{proj_name}': stopped {stopped} service(s)")
    }

    pub fn stop_all(&mut self) {
        let keys: Vec<String> = self.running.keys().cloned().collect();
        for key in keys {
            if let Some(mut rs) = self.running.remove(&key) {
                terminate_child(&mut rs);
            }
        }
    }

    pub fn get_service_logs(&self, proj_name: &str, svc_name: &str) -> Vec<String> {
        let key = Self::service_key(proj_name, svc_name);
        let Some(rs) = self.running.get(&key) else {
            return vec!["(service stopped — press [s] to start)".to_string()];
        };
        rs.logs
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn get_project_logs(&self, proj_name: &str) -> Vec<String> {
        let Some(logs) = self.project_logs.get(proj_name) else {
            return vec!["(no logs yet — press [s] to start all services in this project)".to_string()];
        };
        logs.lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }
}

fn terminate_child(rs: &mut RunningService) {
    unsafe {
        libc::kill(-rs.pid, libc::SIGTERM);
    }
    let _ = rs.child.kill();
    let _ = rs.child.wait();
}

fn push_log(logs: &Arc<Mutex<VecDeque<String>>>, line: String) {
    if let Ok(mut guard) = logs.lock() {
        if guard.len() >= MAX_LOG_LINES {
            guard.pop_front();
        }
        guard.push_back(line);
    }
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if matches!(chars.peek(), Some('[')) {
                chars.next();
                for nc in chars.by_ref() {
                    if nc.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

fn extract_port_from_log(line: &str) -> Option<u16> {
    let patterns = [
        "http://localhost:",
        "https://localhost:",
        "http://127.0.0.1:",
        "https://127.0.0.1:",
        "http://0.0.0.0:",
        "http://[::1]:",
    ];
    for pat in patterns {
        if let Some(pos) = line.find(pat) {
            let after = &line[pos + pat.len()..];
            let end = after
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(after.len());
            if let Ok(port) = after[..end].parse::<u16>() {
                if port > 0 {
                    return Some(port);
                }
            }
        }
    }
    None
}

const SKIP_SUBDIRS: &[&str] = &[
    "node_modules",
    "target",
    "build",
    "dist",
    ".git",
    ".gradle",
    ".venv",
    "venv",
    "android",
    "ios",
    "public",
    "assets",
    "src",
];

pub fn discover_projects(home: &Path) -> Vec<ProjectGroup> {
    let roots = [home.join("My Profile"), home.join("Coding")];
    let mut groups = Vec::new();
    let mut seen_names = HashSet::new();

    for root in roots {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let Some(raw_name) = dir.file_name().map(|n| n.to_string_lossy().to_string()) else {
                continue;
            };
            if raw_name.starts_with('.') {
                continue;
            }

            let services = discover_services_in_project(&dir);
            if services.is_empty() {
                continue;
            }

            let name = if seen_names.insert(raw_name.clone()) {
                raw_name
            } else {
                let parent = root
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                format!("{parent}/{raw_name}")
            };

            let expanded = services.len() > 1 && groups.len() < 3;
            groups.push(ProjectGroup {
                name,
                root: dir,
                services,
                expanded,
            });
        }
    }

    groups.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    groups
}

fn discover_services_in_project(project_root: &Path) -> Vec<ServiceDef> {
    let mut services = Vec::new();
    let mut seen_cwds = HashSet::new();

    // 1. Check docker-compose at root
    if has_compose(project_root) {
        services.push(ServiceDef {
            name: "docker".to_string(),
            cwd: project_root.to_path_buf(),
            command: "docker compose up".to_string(),
            port: None,
            kind: "compose".to_string(),
        });
        seen_cwds.insert(project_root.to_path_buf());
    }

    // 2. Check monorepo subdirs (depth 1 + apps/* + packages/*)
    let mut candidate_dirs = Vec::new();
    if let Ok(rd) = fs::read_dir(project_root) {
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_dir() {
                continue;
            }
            let fname = e.file_name().to_string_lossy().to_string();
            if fname.starts_with('.') || SKIP_SUBDIRS.contains(&fname.as_str()) {
                continue;
            }
            if fname == "apps" || fname == "packages" || fname == "services" {
                if let Ok(sub_rd) = fs::read_dir(&p) {
                    for se in sub_rd.flatten() {
                        let sp = se.path();
                        if sp.is_dir() {
                            candidate_dirs.push(sp);
                        }
                    }
                }
            } else {
                candidate_dirs.push(p);
            }
        }
    }

    candidate_dirs.sort();
    for sub in candidate_dirs {
        if let Some(svc) = inspect_service_dir(&sub, false) {
            seen_cwds.insert(sub);
            services.push(svc);
        }
    }

    // 3. Check root package.json if no sub-services found (or if root itself has dev script and isn't already added)
    if !seen_cwds.contains(project_root) {
        if let Some(mut svc) = inspect_service_dir(project_root, true) {
            if services.is_empty() {
                svc.name = "app".to_string();
            } else {
                svc.name = "root".to_string();
            }
            services.push(svc);
        }
    }

    services
}

fn has_compose(dir: &Path) -> bool {
    dir.join("docker-compose.yml").exists()
        || dir.join("docker-compose.yaml").exists()
        || dir.join("compose.yml").exists()
}

fn inspect_service_dir(dir: &Path, skip_compose: bool) -> Option<ServiceDef> {
    let name = dir.file_name()?.to_string_lossy().to_string();

    if !skip_compose && has_compose(dir) {
        return Some(ServiceDef {
            name,
            cwd: dir.to_path_buf(),
            command: "docker compose up".to_string(),
            port: None,
            kind: "compose".to_string(),
        });
    }

    let pkg_path = dir.join("package.json");
    if pkg_path.exists() {
        if let Ok(text) = fs::read_to_string(&pkg_path) {
            let has_tauri = dir.join("src-tauri").exists();
            let (cmd, port, kind) = if has_tauri && text.contains("\"tauri\"") {
                ("npm run tauri dev", Some(5173), "tauri")
            } else if text.contains("\"dev\"") {
                let p = if text.contains("vite") {
                    Some(5173)
                } else {
                    Some(3000)
                };
                ("npm run dev", p, "node")
            } else if text.contains("\"start\"") {
                ("npm start", Some(3000), "node")
            } else {
                return None;
            };
            return Some(ServiceDef {
                name,
                cwd: dir.to_path_buf(),
                command: cmd.to_string(),
                port,
                kind: kind.to_string(),
            });
        }
    }

    None
}

fn escape_toml(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn unquote_toml(s: &str) -> String {
    let t = s.trim();
    if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 {
        t[1..t.len() - 1]
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
    } else {
        t.to_string()
    }
}

pub fn save_projects_toml(path: &Path, projects: &[ProjectGroup]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut out = String::from(
        "# portguard multi-service project stacks\n# Each [[project]] can contain multiple [[project.service]] entries.\n\n",
    );
    for proj in projects {
        out.push_str("[[project]]\n");
        out.push_str(&format!("name = \"{}\"\n", escape_toml(&proj.name)));
        out.push_str(&format!(
            "root = \"{}\"\n\n",
            escape_toml(&proj.root.to_string_lossy())
        ));
        for svc in &proj.services {
            out.push_str("  [[project.service]]\n");
            out.push_str(&format!("  name = \"{}\"\n", escape_toml(&svc.name)));
            out.push_str(&format!(
                "  cwd = \"{}\"\n",
                escape_toml(&svc.cwd.to_string_lossy())
            ));
            out.push_str(&format!("  command = \"{}\"\n", escape_toml(&svc.command)));
            out.push_str(&format!("  kind = \"{}\"\n", escape_toml(&svc.kind)));
            if let Some(p) = svc.port {
                out.push_str(&format!("  port = {p}\n"));
            }
            out.push('\n');
        }
    }
    fs::write(path, out)
}

pub fn parse_projects_toml(path: &Path) -> Vec<ProjectGroup> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut projects: Vec<ProjectGroup> = Vec::new();
    let mut cur_proj: Option<ProjectGroup> = None;
    let mut cur_svc: Option<ServiceDef> = None;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[project]]" {
            if let (Some(p), Some(s)) = (cur_proj.as_mut(), cur_svc.take()) {
                if !s.name.is_empty() && !s.command.is_empty() {
                    p.services.push(s);
                }
            }
            if let Some(p) = cur_proj.take() {
                if !p.name.is_empty() && !p.services.is_empty() {
                    projects.push(p);
                }
            }
            cur_proj = Some(ProjectGroup {
                name: String::new(),
                root: PathBuf::new(),
                services: Vec::new(),
                expanded: false,
            });
            continue;
        }
        if line == "[[project.service]]" {
            if let (Some(p), Some(s)) = (cur_proj.as_mut(), cur_svc.take()) {
                if !s.name.is_empty() && !s.command.is_empty() {
                    p.services.push(s);
                }
            }
            cur_svc = Some(ServiceDef {
                name: String::new(),
                cwd: PathBuf::new(),
                command: String::new(),
                port: None,
                kind: "custom".to_string(),
            });
            continue;
        }

        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if let Some(ref mut s) = cur_svc {
                match key {
                    "name" => s.name = unquote_toml(val),
                    "cwd" => s.cwd = PathBuf::from(unquote_toml(val)),
                    "command" => s.command = unquote_toml(val),
                    "kind" => s.kind = unquote_toml(val),
                    "port" => s.port = val.parse().ok(),
                    _ => {}
                }
            } else if let Some(ref mut p) = cur_proj {
                match key {
                    "name" => p.name = unquote_toml(val),
                    "root" => p.root = PathBuf::from(unquote_toml(val)),
                    _ => {}
                }
            }
        }
    }

    if let (Some(p), Some(s)) = (cur_proj.as_mut(), cur_svc.take()) {
        if !s.name.is_empty() && !s.command.is_empty() {
            p.services.push(s);
        }
    }
    if let Some(p) = cur_proj.take() {
        if !p.name.is_empty() && !p.services.is_empty() {
            projects.push(p);
        }
    }

    for (i, p) in projects.iter_mut().enumerate() {
        if p.services.len() > 1 && i < 3 {
            p.expanded = true;
        }
    }

    projects
}
