use std::process::Command;

use crate::types::DockerContainer;

pub fn list_containers() -> Result<Vec<DockerContainer>, String> {
    let output = Command::new("docker")
        .args([
            "ps",
            "-a",
            "--format",
            "{{.ID}}\t{{.Names}}\t{{.Image}}\t{{.State}}\t{{.Status}}\t{{.Ports}}",
        ])
        .output()
        .map_err(|e| format!("docker not available: {e}"))?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(err.trim().to_string());
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut list = Vec::new();
    for line in stdout.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 5 {
            continue;
        }
        list.push(DockerContainer {
            id: cols[0].to_string(),
            name: cols[1].to_string(),
            image: cols[2].to_string(),
            state: cols[3].to_string(),
            status: cols[4].to_string(),
            ports: cols.get(5).copied().unwrap_or("").to_string(),
        });
    }

    // Running containers first, then alphabetical
    list.sort_by(|a, b| {
        let a_run = a.state == "running";
        let b_run = b.state == "running";
        b_run.cmp(&a_run).then_with(|| a.name.cmp(&b.name))
    });

    Ok(list)
}

#[derive(Debug, Clone, Copy)]
pub enum DockerAction {
    Start,
    Stop,
    Restart,
}

impl DockerAction {
    pub fn as_str(self) -> &'static str {
        match self {
            DockerAction::Start => "start",
            DockerAction::Stop => "stop",
            DockerAction::Restart => "restart",
        }
    }
}

pub fn run_docker_action(id: &str, action: DockerAction) -> Result<String, String> {
    let output = Command::new("docker")
        .args([action.as_str(), id])
        .output()
        .map_err(|e| format!("docker exec failed: {e}"))?;

    if output.status.success() {
        Ok(format!("docker {} {} succeeded", action.as_str(), id))
    } else {
        let err = String::from_utf8_lossy(&output.stderr);
        Err(format!("docker {} failed: {}", action.as_str(), err.trim()))
    }
}

pub fn fetch_container_logs(id: &str, tail: usize) -> Vec<String> {
    let Ok(output) = Command::new("docker")
        .args(["logs", "--tail", &tail.to_string(), id])
        .output()
    else {
        return vec!["Failed to run docker logs".to_string()];
    };

    let mut lines = Vec::new();
    for l in String::from_utf8_lossy(&output.stdout).lines() {
        lines.push(l.to_string());
    }
    for l in String::from_utf8_lossy(&output.stderr).lines() {
        lines.push(l.to_string());
    }
    if lines.is_empty() {
        lines.push("(no log output)".to_string());
    }
    lines
}
