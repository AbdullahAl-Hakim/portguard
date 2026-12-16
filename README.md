# portguard

Developer Port, RAM, Docker & Multi-Service Project Control Center TUI built with **Rust + Ratatui**.

## Features
- **`[1] Ports`:** Lists listening TCP/UDP ports with PID, process name, live RAM (`VmRSS`), bind address, and command line. Kill processes (`x` SIGTERM / `K` SIGKILL) or open `http://localhost:<port>` in browser (`o`).
- **`[2] Docker`:** Start (`s`), stop (`x`), restart (`R`), and view live container logs (`l`) directly in the terminal.
- **`[3] Projects`:** Auto-discovers single-app & monorepo projects (`apps/*`, `docker-compose.yml`, `package.json`, Tauri) in `~/My Profile` & `~/Coding` into `~/.config/portguard/projects.toml`. Start/stop an entire project stack (`s`/`x` on a project row) or individual sub-services, with live auto-detected ports and color-coded combined logs.

## Usage
```bash
# Launch interactive TUI
portguard

# Open directly on Docker or Projects tab
portguard --tab docker
portguard --tab projects

# Quick non-interactive summary
portguard --summary
```
