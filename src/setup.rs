use std::path::Path;

use crate::agent::{Agent, Dirs};
use crate::config::Config;
use crate::context;
use crate::init;
use crate::vault::Vault;
use crate::{antigravity, claude, codex, copilot, cursor, hermes, omp, opencode, skills};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Setup,
    Check,
    Uninstall,
}

// One line per item; false when something needs the user (check fails on it, setup only reports it).
pub fn run(mode: Mode, only: Option<Agent>) -> Result<(Vec<String>, bool), String> {
    let home = std::env::home_dir().ok_or("cannot find the home folder")?;
    let dirs = Dirs::from_env(home);
    let (mut lines, mut ok) = vault(mode)?;
    let before = lines.len();
    for agent in only.map_or(Agent::ALL.to_vec(), |a| vec![a]) {
        for outcome in report(agent, mode, &dirs, only.is_some()) {
            ok &= outcome.ok;
            lines.push(outcome.line(agent));
        }
    }
    if lines.len() == before {
        let names: Vec<&str> = Agent::ALL.iter().map(|a| a.name()).collect();
        lines.push(format!(
            "agents: none found (supported: {})",
            names.join(", ")
        ));
    }
    Ok((lines, ok))
}

fn vault(mode: Mode) -> Result<(Vec<String>, bool), String> {
    if !Config::is_set() {
        return match mode {
            Mode::Setup => {
                let created = init::init(None)?;
                // init's first line names the vault itself: "vault found at …" becomes "vault: found at …".
                let lines = created
                    .lines()
                    .map(|line| format!("vault: {}", line.strip_prefix("vault ").unwrap_or(line)));
                Ok((lines.collect(), true))
            }
            Mode::Check => Ok((
                vec!["vault: none yet: run `petit-poucet setup`".into()],
                false,
            )),
            Mode::Uninstall => Ok((vec![], true)),
        };
    }
    let config = Config::load()?;
    if mode == Mode::Uninstall {
        let kept = format!("vault: kept at {}", config.vault.display());
        return Ok((vec![kept], true));
    }
    let warning = match mode {
        Mode::Setup => match init::update_vault_files(&config) {
            Ok(warning) => warning,
            Err(e) => return Ok((vec![format!("vault: {e}")], false)),
        },
        _ => None,
    };
    Ok(match Vault::load(&config.vault) {
        Ok(vault) => {
            let mut lines = vec![format!(
                "vault: {} ({} notes)",
                config.vault.display(),
                vault.notes.len()
            )];
            lines.extend(
                warning
                    .iter()
                    .flat_map(|w| w.lines())
                    .map(|l| format!("vault: {l}")),
            );
            if mode == Mode::Check {
                let max = config.limits.session_start_max_bytes;
                lines.extend(
                    context::over_budget(&vault, max)
                        .into_iter()
                        .map(|(file, message)| format!("vault: warning: {file}: {message}")),
                );
            }
            (lines, true)
        }
        Err(e) => (vec![format!("vault: {e}")], false),
    })
}

pub(crate) enum Part {
    Wiring,
    Skills,
}

pub(crate) struct Outcome {
    pub part: Part,
    pub text: String,
    pub ok: bool,
}

impl Outcome {
    fn new(part: Part, (text, ok): (String, bool)) -> Self {
        Self { part, text, ok }
    }

    fn line(&self, agent: Agent) -> String {
        let suffix = match self.part {
            Part::Wiring => "",
            Part::Skills => " skills",
        };
        format!("{}{suffix}: {}", agent.name(), self.text)
    }
}

pub(crate) fn repair_command(agent: Agent) -> String {
    format!("petit-poucet setup --agent {}", agent.flag())
}

// An agent not on this machine is only mentioned when the user named it.
pub(crate) fn report(agent: Agent, mode: Mode, dirs: &Dirs, named: bool) -> Vec<Outcome> {
    if !agent.installed(dirs) {
        let absent = ("not found on this machine".to_string(), true);
        return named
            .then(|| Outcome::new(Part::Wiring, absent))
            .into_iter()
            .collect();
    }
    let mut outcomes = Vec::new();
    if let Some((text, ok)) = old_plugin(agent, mode, dirs) {
        outcomes.push(Outcome::new(Part::Wiring, (text, ok)));
        // Its hooks would run next to the new ones.
        if !ok {
            return outcomes;
        }
    }
    let wiring = by_config(agent, mode, dirs).unwrap_or_else(|e| (e, false));
    let skills = by_skills(agent, mode, dirs).unwrap_or_else(|e| (e, false));
    outcomes.push(Outcome::new(Part::Wiring, wiring));
    outcomes.push(Outcome::new(Part::Skills, skills));
    outcomes
}

fn old_plugin(agent: Agent, mode: Mode, dirs: &Dirs) -> Option<(String, bool)> {
    let command = agent.old_plugin()?;
    if !agent.plugin_installed(dirs) {
        return None;
    }
    if mode == Mode::Check {
        let fix = format!("run `{}`", repair_command(agent));
        return Some((
            format!("its old petit-poucet plugin is still installed: {fix}"),
            false,
        ));
    }
    let removed = std::process::Command::new(command[0])
        .args(&command[1..])
        .output()
        .map_err(|e| e.to_string())
        .and_then(|out| match out.status.success() {
            true => Ok(()),
            false => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
        });
    Some(match removed {
        Ok(()) => ("removed its old petit-poucet plugin".to_string(), true),
        Err(e) => (
            format!(
                "couldn't remove its old petit-poucet plugin ({e}): run `{}`, then `petit-poucet setup` again",
                command.join(" ")
            ),
            false,
        ),
    })
}

fn by_config(agent: Agent, mode: Mode, dirs: &Dirs) -> Result<(String, bool), String> {
    let exe = || std::env::current_exe().map_err(|e| e.to_string());
    let home = &dirs.home;
    let (setup, check, uninstall, dir): (Setup, Check, Uninstall, _) = match agent {
        Agent::Codex => (
            codex::setup,
            codex::check,
            codex::uninstall,
            dirs.codex.clone(),
        ),
        Agent::Cursor => (
            cursor::setup,
            cursor::check,
            cursor::uninstall,
            home.join(".cursor"),
        ),
        Agent::Antigravity => (
            antigravity::setup,
            antigravity::check,
            antigravity::uninstall,
            antigravity::dir(home),
        ),
        Agent::Claude => (
            claude::setup,
            claude::check,
            claude::uninstall,
            home.to_path_buf(),
        ),
        Agent::Copilot => (
            copilot::setup,
            copilot::check,
            copilot::uninstall,
            dirs.copilot.clone(),
        ),
        Agent::Opencode => (
            opencode::setup,
            opencode::check,
            opencode::uninstall,
            opencode::dir(home),
        ),
        Agent::Omp => (omp::setup, omp::check, omp::uninstall, omp::dir(home)),
        Agent::Hermes => (
            hermes::setup,
            hermes::check,
            hermes::uninstall,
            dirs.hermes.clone(),
        ),
    };
    match mode {
        Mode::Setup => Ok((setup(&dir, &exe()?)?, true)),
        Mode::Check => check(&dir),
        Mode::Uninstall => Ok((uninstall(&dir)?, true)),
    }
}

fn by_skills(agent: Agent, mode: Mode, dirs: &Dirs) -> Result<(String, bool), String> {
    match mode {
        Mode::Setup => Ok((skills::setup(agent, dirs)?, true)),
        Mode::Check => Ok(skills::check(agent, dirs)),
        Mode::Uninstall => Ok((skills::uninstall(agent, dirs)?, true)),
    }
}

type Setup = fn(&Path, &Path) -> Result<String, String>;
type Check = fn(&Path) -> Result<(String, bool), String>;
type Uninstall = fn(&Path) -> Result<String, String>;
