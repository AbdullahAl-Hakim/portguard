use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use crossterm::event::KeyCode;

use crate::services::ProjectManager;
use crate::sys::docker::{
    DockerAction, fetch_container_logs, list_containers, run_docker_action,
};
use crate::sys::ports::{kill_pid, list_active_ports};
use crate::sys::{open_url, read_mem_info};
use crate::types::{DockerContainer, MemInfo, PortEntry, Tab};

pub enum BgMsg {
    RefreshDone {
        mem: MemInfo,
        ports: Vec<PortEntry>,
        docker: Result<Vec<DockerContainer>, String>,
    },
    DockerActionDone(Result<String, String>),
    DockerLogsDone(String, Vec<String>),
}

#[derive(Debug, Clone)]
pub struct PendingKill {
    pub pid: i32,
    pub process: String,
    pub port: u16,
    pub force: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectRow {
    Project(usize),
    Service(usize, usize),
}

pub struct App {
    pub tab: Tab,
    pub home: PathBuf,
    pub mem: MemInfo,

    pub ports: Vec<PortEntry>,
    pub ports_cursor: usize,

    pub containers: Vec<DockerContainer>,
    pub docker_error: Option<String>,
    pub docker_cursor: usize,
    pub docker_logs_target: Option<String>,
    pub docker_logs: Vec<String>,

    pub services: ProjectManager,
    pub proj_cursor: usize,

    pub show_logs: bool,
    pub search_mode: bool,
    pub search_query: String,

    pub busy: bool,
    pub spinner_tick: usize,
    pub status_msg: String,
    pub pending_kill: Option<PendingKill>,

    last_refresh: Instant,
    refreshing: bool,
    tx: Sender<BgMsg>,
    rx: Receiver<BgMsg>,
}

impl App {
    pub fn new(home: PathBuf, initial_tab: Tab) -> Self {
        let (tx, rx) = mpsc::channel();
        let services = ProjectManager::load_or_discover(&home);
        let mem = read_mem_info();

        let mut app = Self {
            tab: initial_tab,
            home,
            mem,
            ports: Vec::new(),
            ports_cursor: 0,
            containers: Vec::new(),
            docker_error: None,
            docker_cursor: 0,
            docker_logs_target: None,
            docker_logs: Vec::new(),
            services,
            proj_cursor: 0,
            show_logs: false,
            search_mode: false,
            search_query: String::new(),
            busy: false,
            spinner_tick: 0,
            status_msg: "Ready".to_string(),
            pending_kill: None,
            last_refresh: Instant::now() - Duration::from_secs(10),
            refreshing: false,
            tx,
            rx,
        };

        app.trigger_refresh();
        app
    }

    pub fn trigger_refresh(&mut self) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        self.last_refresh = Instant::now();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let mem = read_mem_info();
            let ports = list_active_ports();
            let docker = list_containers();
            let _ = tx.send(BgMsg::RefreshDone { mem, ports, docker });
        });
    }

    pub fn tick(&mut self) {
        self.spinner_tick = self.spinner_tick.wrapping_add(1);
        self.services.poll_children();

        if self.last_refresh.elapsed() >= Duration::from_millis(2500) && !self.refreshing {
            self.trigger_refresh();
        }

        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                BgMsg::RefreshDone { mem, ports, docker } => {
                    self.refreshing = false;
                    self.mem = mem;
                    self.ports = ports;
                    let vis_ports = self.visible_port_indices().len();
                    if vis_ports == 0 {
                        self.ports_cursor = 0;
                    } else if self.ports_cursor >= vis_ports {
                        self.ports_cursor = vis_ports - 1;
                    }

                    match docker {
                        Ok(list) => {
                            self.docker_error = None;
                            self.containers = list;
                            if self.containers.is_empty() {
                                self.docker_cursor = 0;
                            } else if self.docker_cursor >= self.containers.len() {
                                self.docker_cursor = self.containers.len() - 1;
                            }
                        }
                        Err(e) => {
                            self.docker_error = Some(e);
                            self.containers.clear();
                            self.docker_cursor = 0;
                        }
                    }
                }
                BgMsg::DockerActionDone(res) => {
                    self.busy = false;
                    match res {
                        Ok(msg) => self.status_msg = msg,
                        Err(err) => self.status_msg = err,
                    }
                    self.trigger_refresh();
                }
                BgMsg::DockerLogsDone(name, lines) => {
                    self.busy = false;
                    self.docker_logs_target = Some(name);
                    self.docker_logs = lines;
                    self.show_logs = true;
                }
            }
        }
    }

    pub fn visible_port_indices(&self) -> Vec<usize> {
        let q = self.search_query.to_ascii_lowercase();
        self.ports
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                q.is_empty()
                    || p.port.to_string().contains(&q)
                    || p.process.to_ascii_lowercase().contains(&q)
                    || p.cmdline.to_ascii_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn visible_project_rows(&self) -> Vec<ProjectRow> {
        let q = self.search_query.to_ascii_lowercase();
        let mut rows = Vec::new();
        for (p_idx, proj) in self.services.projects.iter().enumerate() {
            let proj_match = q.is_empty() || proj.name.to_ascii_lowercase().contains(&q);
            let matching_svcs: Vec<usize> = proj
                .services
                .iter()
                .enumerate()
                .filter(|(_, s)| {
                    proj_match
                        || s.name.to_ascii_lowercase().contains(&q)
                        || s.command.to_ascii_lowercase().contains(&q)
                })
                .map(|(i, _)| i)
                .collect();

            if !proj_match && matching_svcs.is_empty() {
                continue;
            }

            rows.push(ProjectRow::Project(p_idx));
            if proj.expanded || !q.is_empty() {
                for s_idx in matching_svcs {
                    rows.push(ProjectRow::Service(p_idx, s_idx));
                }
            }
        }
        rows
    }

    pub fn handle_key(&mut self, code: KeyCode) -> bool {
        if let Some(pending) = self.pending_kill.clone() {
            match code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    self.pending_kill = None;
                    match kill_pid(pending.pid, pending.force) {
                        Ok(()) => {
                            let sig = if pending.force { "SIGKILL" } else { "SIGTERM" };
                            self.status_msg = format!(
                                "Sent {sig} to {} (PID {}, port {})",
                                pending.process, pending.pid, pending.port
                            );
                            self.trigger_refresh();
                        }
                        Err(e) => self.status_msg = e,
                    }
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                    self.pending_kill = None;
                    self.status_msg = "Kill cancelled".to_string();
                }
                _ => {}
            }
            return false;
        }

        if self.search_mode {
            match code {
                KeyCode::Esc | KeyCode::Enter => self.search_mode = false,
                KeyCode::Backspace => {
                    self.search_query.pop();
                    self.ports_cursor = 0;
                    self.proj_cursor = 0;
                }
                KeyCode::Char(c) => {
                    self.search_query.push(c);
                    self.ports_cursor = 0;
                    self.proj_cursor = 0;
                }
                _ => {}
            }
            return false;
        }

        match code {
            KeyCode::Char('q') => return true,
            KeyCode::Char('1') => {
                self.tab = Tab::Ports;
                return false;
            }
            KeyCode::Char('2') => {
                self.tab = Tab::Docker;
                return false;
            }
            KeyCode::Char('3') => {
                self.tab = Tab::Projects;
                return false;
            }
            KeyCode::Tab => {
                self.tab = match self.tab {
                    Tab::Ports => Tab::Docker,
                    Tab::Docker => Tab::Projects,
                    Tab::Projects => Tab::Ports,
                };
                return false;
            }
            KeyCode::Char('/') => {
                self.search_mode = true;
                return false;
            }
            KeyCode::Char('r') => {
                self.status_msg = "Refreshing...".to_string();
                self.trigger_refresh();
                return false;
            }
            _ => {}
        }

        match self.tab {
            Tab::Ports => self.handle_ports_key(code),
            Tab::Docker => self.handle_docker_key(code),
            Tab::Projects => self.handle_projects_key(code),
        }

        false
    }

    fn handle_ports_key(&mut self, code: KeyCode) {
        let vis = self.visible_port_indices();
        let len = vis.len();
        match code {
            KeyCode::Down | KeyCode::Char('j') if len > 0 => {
                self.ports_cursor = (self.ports_cursor + 1).min(len - 1);
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.ports_cursor = self.ports_cursor.saturating_sub(1);
            }
            KeyCode::Char('x') | KeyCode::Char('K') => {
                if let Some(&idx) = vis.get(self.ports_cursor) {
                    let entry = &self.ports[idx];
                    if let Some(pid) = entry.pid {
                        self.pending_kill = Some(PendingKill {
                            pid,
                            process: entry.process.clone(),
                            port: entry.port,
                            force: code == KeyCode::Char('K'),
                        });
                    } else {
                        self.status_msg =
                            "No PID visible (owned by root — run with sudo to kill)".to_string();
                    }
                }
            }
            KeyCode::Char('o') => {
                if let Some(&idx) = vis.get(self.ports_cursor) {
                    let port = self.ports[idx].port;
                    match open_url(port) {
                        Ok(()) => self.status_msg = format!("Opened http://localhost:{port}"),
                        Err(e) => self.status_msg = e,
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_docker_key(&mut self, code: KeyCode) {
        let len = self.containers.len();
        match code {
            KeyCode::Down | KeyCode::Char('j') if len > 0 => {
                self.docker_cursor = (self.docker_cursor + 1).min(len - 1);
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.docker_cursor = self.docker_cursor.saturating_sub(1);
            }
            KeyCode::Char('s') => self.spawn_docker_action(DockerAction::Start),
            KeyCode::Char('x') => self.spawn_docker_action(DockerAction::Stop),
            KeyCode::Char('R') => self.spawn_docker_action(DockerAction::Restart),
            KeyCode::Char('l') => {
                if let Some(c) = self.containers.get(self.docker_cursor) {
                    if self.docker_logs_target.as_deref() == Some(c.name.as_str())
                        && self.show_logs
                    {
                        self.show_logs = false;
                        return;
                    }
                    let id = c.id.clone();
                    let name = c.name.clone();
                    self.busy = true;
                    self.status_msg = format!("Fetching logs for {name}...");
                    let tx = self.tx.clone();
                    thread::spawn(move || {
                        let lines = fetch_container_logs(&id, 30);
                        let _ = tx.send(BgMsg::DockerLogsDone(name, lines));
                    });
                }
            }
            _ => {}
        }
    }

    fn spawn_docker_action(&mut self, action: DockerAction) {
        if self.busy {
            return;
        }
        let Some(c) = self.containers.get(self.docker_cursor) else {
            return;
        };
        let id = c.id.clone();
        let name = c.name.clone();
        self.busy = true;
        self.status_msg = format!("Running docker {} {}...", action.as_str(), name);
        let tx = self.tx.clone();
        thread::spawn(move || {
            let res = run_docker_action(&id, action);
            let _ = tx.send(BgMsg::DockerActionDone(res));
        });
    }

    fn handle_projects_key(&mut self, code: KeyCode) {
        let rows = self.visible_project_rows();
        let len = rows.len();
        if self.proj_cursor >= len && len > 0 {
            self.proj_cursor = len - 1;
        }

        match code {
            KeyCode::Down | KeyCode::Char('j') if len > 0 => {
                self.proj_cursor = (self.proj_cursor + 1).min(len - 1);
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.proj_cursor = self.proj_cursor.saturating_sub(1);
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                if let Some(&ProjectRow::Project(p_idx)) = rows.get(self.proj_cursor) {
                    self.services.projects[p_idx].expanded =
                        !self.services.projects[p_idx].expanded;
                }
            }
            KeyCode::Char('s') => {
                if let Some(&row) = rows.get(self.proj_cursor) {
                    match row {
                        ProjectRow::Project(p_idx) => {
                            self.services.projects[p_idx].expanded = true;
                            self.status_msg = self.services.start_project_all(p_idx);
                            self.show_logs = true;
                        }
                        ProjectRow::Service(p_idx, s_idx) => {
                            match self.services.start_service(p_idx, s_idx) {
                                Ok(msg) => {
                                    self.status_msg = msg;
                                    self.show_logs = true;
                                }
                                Err(e) => self.status_msg = e,
                            }
                        }
                    }
                }
            }
            KeyCode::Char('x') => {
                if let Some(&row) = rows.get(self.proj_cursor) {
                    match row {
                        ProjectRow::Project(p_idx) => {
                            self.status_msg = self.services.stop_project_all(p_idx);
                        }
                        ProjectRow::Service(p_idx, s_idx) => {
                            match self.services.stop_service(p_idx, s_idx) {
                                Ok(msg) => self.status_msg = msg,
                                Err(e) => self.status_msg = e,
                            }
                        }
                    }
                }
            }
            KeyCode::Char('o') => {
                if let Some(&ProjectRow::Service(p_idx, s_idx)) = rows.get(self.proj_cursor) {
                    let proj = &self.services.projects[p_idx];
                    let svc = &proj.services[s_idx];
                    if let Some(port) = self.services.active_port(&proj.name, &svc.name, svc.port) {
                        match open_url(port) {
                            Ok(()) => self.status_msg = format!("Opened http://localhost:{port}"),
                            Err(e) => self.status_msg = e,
                        }
                    } else {
                        self.status_msg = "No port detected for this service yet".to_string();
                    }
                }
            }
            KeyCode::Char('d') => {
                let added = self.services.rediscover(&self.home);
                self.status_msg = format!(
                    "Discovered {added} new project(s) -> {}",
                    self.services.config_path.display()
                );
            }
            KeyCode::Char('l') => {
                self.show_logs = !self.show_logs;
            }
            _ => {}
        }
    }
}
