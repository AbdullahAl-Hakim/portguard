mod services;
mod sys;
mod tui;
mod types;

use std::env;
use std::path::PathBuf;

use clap::{Parser, ValueEnum};

use crate::services::ProjectManager;
use crate::sys::docker::list_containers;
use crate::sys::ports::list_active_ports;
use crate::sys::read_mem_info;
use crate::tui::app::App;
use crate::types::{Tab, format_bytes};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliTab {
    Ports,
    Docker,
    Projects,
}

#[derive(Parser, Debug)]
#[command(
    name = "portguard",
    version,
    about = "Developer Port, RAM, Docker & Multi-Service Project Control Center TUI"
)]
struct Cli {
    /// Initial tab to open
    #[arg(short, long, value_enum, default_value_t = CliTab::Ports)]
    tab: CliTab,

    /// Print a quick non-interactive summary and exit
    #[arg(long)]
    summary: bool,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));

    if cli.summary {
        let mem = read_mem_info();
        println!(
            "RAM: {} / {} ({:.1}%) | Swap: {} / {}\n",
            format_bytes(mem.ram_used),
            format_bytes(mem.ram_total),
            mem.ram_percent(),
            format_bytes(mem.swap_used),
            format_bytes(mem.swap_total),
        );

        let ports = list_active_ports();
        println!("=== Active Ports ({}) ===", ports.len());
        for p in ports.iter().take(12) {
            println!(
                "  {:<4} :{:>5}  PID:{:<7}  {:>9}  {}",
                p.proto,
                p.port,
                p.pid.map(|v| v.to_string()).unwrap_or_else(|| "root".into()),
                if p.ram_bytes > 0 {
                    format_bytes(p.ram_bytes)
                } else {
                    "-".into()
                },
                p.process
            );
        }

        println!("\n=== Docker Containers ===");
        match list_containers() {
            Ok(list) if list.is_empty() => println!("  (none)"),
            Ok(list) => {
                for c in list.iter().take(12) {
                    println!("  [{:<7}] {:<26} {}", c.state, c.name, c.status);
                }
            }
            Err(e) => println!("  (unavailable: {e})"),
        }

        let mgr = ProjectManager::load_or_discover(&home);
        println!("\n=== Project Stacks ({}) ===", mgr.projects.len());
        for proj in &mgr.projects {
            println!("  ▾ {} ({} service(s))", proj.name, proj.services.len());
            for svc in &proj.services {
                println!(
                    "      • {:<16} {:<20} ({})",
                    svc.name,
                    svc.command,
                    svc.cwd.display()
                );
            }
        }
        return Ok(());
    }

    let initial_tab = match cli.tab {
        CliTab::Ports => Tab::Ports,
        CliTab::Docker => Tab::Docker,
        CliTab::Projects => Tab::Projects,
    };

    let app = App::new(home, initial_tab);
    tui::run_tui(app)?;
    Ok(())
}
