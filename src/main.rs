mod agent;
mod antigravity;
mod change;
mod check;
mod checkouts;
mod claude;
mod cleanup;
mod codex;
mod config;
mod context;
mod copilot;
mod cursor;
mod delete;
mod doctor;
mod duplicates;
mod edit;
mod fillers;
mod git;
mod guard;
mod hermes;
mod hook;
mod hook_command;
mod hooks_json;
mod index;
mod init;
mod install;
mod lock;
mod merge_project;
mod migrate;
mod move_note;
mod note;
mod omp;
mod opencode;
mod paging;
mod pair;
mod priority;
mod project;
mod replace;
mod review;
mod review_session;
mod save;
mod search;
mod secrets;
mod server;
mod setup;
mod short_name;
mod skills;
mod split;
mod stale_paths;
mod state;
mod stops;
mod sync;
mod sync_conflict;
mod syncthing;
mod unused;
mod update;
mod upgrade;
mod usage;
mod vault;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};

use crate::config::Config;
use crate::vault::Vault;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve the MCP tools over stdio
    Serve,
    /// Run an agent hook
    Hook {
        event: HookEvent,
        #[arg(long)]
        agent: agent::Agent,
    },
    /// Diagnose the installation without changing it (0 healthy, 1 errors, 2 warnings)
    Doctor {
        /// List every check, not only the problems
        #[arg(long)]
        verbose: bool,
    },
    /// Validate the vault
    Check,
    /// Create a vault (default: ~/agent-memory) and the config file
    Init { path: Option<PathBuf> },
    /// Upgrade an existing vault to the current format
    Migrate,
    /// Move a project's notes, links and remotes into another; update other machines' .stignore first
    MergeProject { from: String, into: String },
    /// Set up memory for the agents on this machine (and create the vault if there's none)
    Setup {
        /// Only this agent
        #[arg(long)]
        agent: Option<agent::Agent>,
        /// Report what's set up, without changing anything; fails if something is missing
        #[arg(long, conflicts_with = "uninstall")]
        check: bool,
        /// Remove petit-poucet from the agents (the vault is kept)
        #[arg(long)]
        uninstall: bool,
    },
    /// Install the latest release, then set up every agent with it
    Update,
    /// Share the vault through Syncthing; with another machine's device ID, pair with it
    Sync { device: Option<String> },
    /// Record the latest release's version: session start runs it in the background
    #[command(hide = true)]
    UpdateCheck,
}

#[derive(Clone, ValueEnum)]
enum HookEvent {
    SessionStart,
    Stop,
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Doctor { verbose } => {
            let items = doctor::run();
            for line in doctor::shown(&items, verbose) {
                println!("{line}");
            }
            return ExitCode::from(doctor::exit_code(&items));
        }
        Command::Check => run_check(),
        Command::Init { path } => init::init(path).map(|msg| {
            println!("{msg}");
            true
        }),
        Command::Serve => Config::load().and_then(server::serve).map(|()| true),
        Command::Migrate => Config::load()
            .and_then(|config| migrate::migrate(&config))
            .map(|report| {
                println!("{report}");
                true
            }),
        Command::MergeProject { from, into } => Config::load()
            .and_then(|config| merge_project::merge_project(&config, &from, &into))
            .map(|report| {
                println!("{report}");
                true
            }),
        Command::Setup {
            agent,
            check,
            uninstall,
        } => run_setup(agent, check, uninstall),
        Command::Update => run_update(),
        Command::Sync { device } => Config::load()
            .and_then(|config| pair::run(&config, device.as_deref()))
            .map(|(lines, ok)| {
                for line in lines {
                    println!("{line}");
                }
                ok
            }),
        Command::Hook { event, agent } => {
            run_hook(event, agent);
            Ok(true)
        }
        Command::UpdateCheck => {
            update::fetch();
            Ok(true)
        }
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("petit-poucet: {e}");
            ExitCode::FAILURE
        }
    }
}

// Hooks never fail the agent's session: problems are reported inside the output.
fn run_hook(event: HookEvent, agent: agent::Agent) {
    let input = serde_json::from_reader(std::io::stdin()).unwrap_or(serde_json::Value::Null);
    let output = match event {
        HookEvent::SessionStart => hook::session_start(agent, &input),
        HookEvent::Stop => hook::stop(agent, &input),
    };
    if let Some(output) = output {
        println!("{output}");
    }
}

fn run_setup(agent: Option<agent::Agent>, check: bool, uninstall: bool) -> Result<bool, String> {
    let mode = match (check, uninstall) {
        (true, _) => setup::Mode::Check,
        (_, true) => setup::Mode::Uninstall,
        _ => setup::Mode::Setup,
    };
    let (lines, ok) = setup::run(mode, agent)?;
    for line in lines {
        println!("{line}");
    }
    Ok(ok || mode != setup::Mode::Check)
}

fn run_check() -> Result<bool, String> {
    let config = Config::load()?;
    let vault = Vault::load(&config.vault)?;
    let issues = check::check(&vault, &config.limits);
    for issue in &issues {
        println!("{issue}");
    }
    let errors = issues
        .iter()
        .filter(|i| i.level == check::Level::Error)
        .count();
    println!(
        "notes: {}, errors: {errors}, warnings: {}",
        vault.notes.len(),
        issues.len() - errors
    );
    if let Some(line) = update::report() {
        println!("{line}");
    }
    Ok(errors == 0)
}

// The new binary sets the agents up: its skills, subagent and hooks are the ones to install.
fn run_update() -> Result<bool, String> {
    // Read before the replacement: on Linux it then names the deleted old file.
    let exe = std::env::current_exe()
        .and_then(dunce::canonicalize)
        .map_err(|e| e.to_string())?;
    let Some(version) = upgrade::upgrade(&exe)? else {
        println!("petit-poucet {} is already up to date", update::CURRENT);
        return Ok(true);
    };
    println!("petit-poucet: updated to {version}");
    let setup = std::process::Command::new(exe)
        .arg("setup")
        .status()
        .map_err(|e| format!("setup: {e}"))?;
    Ok(setup.success())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_is_valid() {
        Cli::command().debug_assert();
    }
}
