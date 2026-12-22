use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};

use crate::config::{Config, Limits};
use crate::{edit, hook_command, note};

const AGENT: &str = "hermes";
const SERVER_KEY: &str = "mcp_servers.petit-poucet";
const HOOKS_KEY: &str = "hooks.pre_llm_call";
// Run before each model call, it answers only the first; Hermes has no hook after an answer for `stop`.
const EVENT: &str = "session-start";
const SPILL_KEY: &str = "hooks.output_spill.max_chars";
// Hermes's own default when the config sets none.
const DEFAULT_SPILL: u64 = 10_000;
const APPROVE: &str = "open `hermes` once and approve petit-poucet's hook when it asks";
// Hermes documents its options as commented-out lines, and its own template runs past serde-saphyr's
// default of 32 buffered comment events, which would otherwise leave Hermes unwired (#280).
const MAX_BUFFERED_COMMENT_EVENTS: usize = 4_096;

#[derive(Debug, PartialEq)]
enum Change {
    Set(&'static str, Value),
    Unset(&'static str),
}

// Only read here: Hermes writes its own file, keeping the user's comments.
fn read_config(dir: &Path) -> Result<Value, String> {
    let path = dir.join("config.yaml");
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(json!({})),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    match text.trim().is_empty() {
        true => Ok(json!({})),
        false => parse_config(&path, &text),
    }
}

fn parse_config(path: &Path, text: &str) -> Result<Value, String> {
    let options = serde_saphyr::options! {
        budget: serde_saphyr::budget! {
            max_buffered_comment_events: MAX_BUFFERED_COMMENT_EVENTS,
        },
    };
    serde_saphyr::from_str_with_options(text, options)
        .map_err(|e| format!("{}: {}", path.display(), note::yaml_error(e)))
}

fn our_hook(exe: &Path) -> Value {
    json!({"command": hook_command::argv_line(exe, EVENT, AGENT), "timeout": 30})
}

fn hooks(config: &Value) -> &[Value] {
    config["hooks"]["pre_llm_call"]
        .as_array()
        .map_or(&[], Vec::as_slice)
}

fn is_ours(hook: &Value) -> bool {
    hook["command"]
        .as_str()
        .is_some_and(|command| hook_command::is_ours(command, AGENT))
}

fn others_hooks(config: &Value) -> Vec<Value> {
    hooks(config)
        .iter()
        .filter(|h| !is_ours(h))
        .cloned()
        .collect()
}

// Hermes cuts a longer hook output down to a preview; a byte is never less than a character.
fn context_max_chars(limits: &Limits) -> u64 {
    limits.session_start_max_bytes as u64
}

fn spill(config: &Value) -> u64 {
    config["hooks"]["output_spill"]["max_chars"]
        .as_u64()
        .unwrap_or(DEFAULT_SPILL)
}

fn setup_changes(config: &Value, exe: &Path, limits: &Limits) -> Vec<Change> {
    let mut changes = Vec::new();
    let server = json!({"command": exe.display().to_string(), "args": ["serve"]});
    if config["mcp_servers"]["petit-poucet"] != server {
        changes.push(Change::Set(SERVER_KEY, server));
    }
    let mut wanted = others_hooks(config);
    wanted.push(our_hook(exe));
    if hooks(config) != wanted {
        changes.push(Change::Set(HOOKS_KEY, json!(wanted)));
    }
    let needed = context_max_chars(limits);
    if spill(config) < needed {
        changes.push(Change::Set(SPILL_KEY, json!(needed)));
    }
    changes
}

// The raised output limit stays: it changes nothing without a hook that needs it.
fn uninstall_changes(config: &Value) -> Vec<Change> {
    let mut changes = Vec::new();
    if !config["mcp_servers"]["petit-poucet"].is_null() {
        changes.push(Change::Unset(SERVER_KEY));
    }
    let others = others_hooks(config);
    match (hooks(config).iter().any(is_ours), others.is_empty()) {
        (false, _) => {}
        (true, true) => changes.push(Change::Unset(HOOKS_KEY)),
        (true, false) => changes.push(Change::Set(HOOKS_KEY, json!(others))),
    }
    changes
}

// `hermes config set` takes a JSON value as it is.
fn run(change: &Change) -> Result<(), String> {
    let mut command = Command::new("hermes");
    let key = match change {
        Change::Set(key, value) => {
            command.args(["config", "set", key, &value.to_string()]);
            key
        }
        Change::Unset(key) => {
            command.args(["config", "unset", key]);
            key
        }
    };
    let out = command
        .output()
        .map_err(|e| format!("can't run `hermes`: {e}"))?;
    match out.status.success() {
        true => Ok(()),
        false => Err(format!(
            "`hermes config` failed on {key}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )),
    }
}

fn apply(dir: &Path, changes: &[Change]) -> Result<(), String> {
    let config = dir.join("config.yaml");
    if let (false, Ok(old)) = (changes.is_empty(), fs::read_to_string(&config)) {
        edit::back_up(&config, &old)?;
    }
    changes.iter().try_for_each(run)
}

pub fn setup(dir: &Path, exe: &Path) -> Result<String, String> {
    let limits = Config::load()?.limits;
    let changes = setup_changes(&read_config(dir)?, exe, &limits);
    apply(dir, &changes)?;
    Ok(match changes.is_empty() {
        true => "already set up".to_string(),
        false => format!("set up (MCP server and hook in config.yaml): {APPROVE}"),
    })
}

pub fn check(dir: &Path) -> Result<(String, bool), String> {
    let config = read_config(dir)?;
    let limits = Config::read()?.config.limits;
    let mut missing = Vec::new();
    match config["mcp_servers"]["petit-poucet"]["command"].as_str() {
        None => missing.push("the MCP server".to_string()),
        Some(path) if !Path::new(path).is_file() => {
            missing.push(format!("{path} (the MCP server's binary)"))
        }
        Some(_) => {}
    }
    if !hooks(&config).iter().any(is_ours) {
        missing.push("the pre_llm_call hook".to_string());
    }
    if spill(&config) < context_max_chars(&limits) {
        missing.push(format!("room for the memory ({SPILL_KEY})"));
    }
    Ok(match missing.is_empty() {
        true => ("set up".to_string(), true),
        false => (
            format!(
                "missing {}: run `petit-poucet setup --agent {AGENT}`",
                missing.join(", ")
            ),
            false,
        ),
    })
}

pub fn uninstall(dir: &Path) -> Result<String, String> {
    let changes = uninstall_changes(&read_config(dir)?);
    apply(dir, &changes)?;
    Ok(match changes.is_empty() {
        true => "nothing to remove".to_string(),
        false => "removed (MCP server and hook)".to_string(),
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn limits() -> Limits {
        Config::new(PathBuf::from("/v")).limits
    }

    // Hermes documents its options as commented-out lines, and its own template holds long runs of them.
    const COMMENT_LINES: usize = 1_500;

    fn comment_run() -> String {
        "  # a documented option Hermes ships commented out\n".repeat(COMMENT_LINES)
    }

    // A config Hermes wrote itself: the comment run sits inside `hooks`, before the nested entry.
    fn hermes_config(exe: &Path) -> String {
        let command = serde_json::to_string(&hook_command::argv_line(exe, EVENT, AGENT)).unwrap();
        let server = serde_json::to_string(&exe.display().to_string()).unwrap();
        format!(
            "hooks:\n{}  pre_llm_call:\n    - command: /usr/bin/theirs\n    - command: {}\n      timeout: 30\n  output_spill:\n    max_chars: {}\nmcp_servers:\n  petit-poucet:\n    command: {}\n    args: [serve]\n",
            comment_run(),
            command,
            context_max_chars(&limits()),
            server,
        )
    }

    fn write_config(dir: &Path, text: &str) {
        fs::write(dir.join("config.yaml"), text).unwrap();
    }

    #[test]
    fn a_long_run_of_comments_before_the_nested_hooks_entry_keeps_the_config() {
        let dir = tempfile::tempdir().unwrap();
        let exe = Path::new("/opt/pp/petit-poucet");
        write_config(dir.path(), &hermes_config(exe));
        let config = read_config(dir.path()).unwrap();
        assert_eq!(
            others_hooks(&config),
            [json!({"command": "/usr/bin/theirs"})],
            "the user's own hook survived the read"
        );
        assert_eq!(
            setup_changes(&config, exe, &limits()),
            [],
            "nothing left to set up"
        );
    }

    // The read stays bounded: a run past the raised limit is an error, never an empty config.
    #[test]
    fn a_comment_run_past_the_limit_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let comments = "  # a documented option\n".repeat(5_000);
        write_config(
            dir.path(),
            &format!("hooks:\n{comments}  pre_llm_call:\n    - command: /usr/bin/theirs\n"),
        );
        let error = read_config(dir.path()).unwrap_err();
        assert!(error.contains("too many consecutive comments"), "{error}");
        assert!(!error.contains('\n'), "one line: {error}");
    }

    #[test]
    fn a_config_that_cannot_be_read_is_not_an_empty_config() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("config.yaml"), [0xff, 0xfe, 0x00]).unwrap();
        assert!(read_config(dir.path()).is_err());
    }

    #[test]
    fn a_hermes_that_never_wrote_a_config_reads_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_config(dir.path()).unwrap(), json!({}));
        write_config(dir.path(), "\n  \n");
        assert_eq!(read_config(dir.path()).unwrap(), json!({}));
    }

    #[test]
    fn setup_adds_its_server_and_hook_and_keeps_the_user_s_hooks() {
        let exe = Path::new("/opt/pp/petit-poucet");
        let theirs = json!({"command": "/usr/bin/theirs"});
        let ours = our_hook(exe);
        let server = json!({"command": "/opt/pp/petit-poucet", "args": ["serve"]});
        let needed = json!(context_max_chars(&limits()));
        assert_eq!(
            setup_changes(
                &json!({"hooks": {"pre_llm_call": [theirs], "output_spill": {"max_chars": 1}}}),
                exe,
                &limits()
            ),
            [
                Change::Set(SERVER_KEY, server.clone()),
                Change::Set(HOOKS_KEY, json!([theirs, ours])),
                Change::Set(SPILL_KEY, needed.clone()),
            ]
        );

        let set_up = json!({
            "mcp_servers": {"petit-poucet": server},
            "hooks": {"pre_llm_call": [theirs, ours], "output_spill": {"max_chars": needed}}
        });
        assert_eq!(setup_changes(&set_up, exe, &limits()), []);
        let moved = Path::new("/new/petit-poucet");
        assert!(
            setup_changes(&set_up, moved, &limits())
                .contains(&Change::Set(HOOKS_KEY, json!([theirs, our_hook(moved)])))
        );
    }

    #[test]
    fn setup_keeps_a_larger_output_limit() {
        let config = json!({"hooks": {"output_spill": {"max_chars": 1_000_000}}});
        let changes = setup_changes(&config, Path::new("/pp"), &limits());
        assert!(
            !changes
                .iter()
                .any(|c| matches!(c, Change::Set(SPILL_KEY, _)))
        );
    }

    #[test]
    fn uninstall_removes_only_its_entries() {
        let exe = Path::new("/pp");
        let theirs = json!({"command": "/usr/bin/theirs"});
        let config = json!({
            "mcp_servers": {"petit-poucet": {"command": "/pp", "args": ["serve"]}},
            "hooks": {"pre_llm_call": [theirs, our_hook(exe)]}
        });
        assert_eq!(
            uninstall_changes(&config),
            [
                Change::Unset(SERVER_KEY),
                Change::Set(HOOKS_KEY, json!([theirs]))
            ]
        );
        let alone = json!({"hooks": {"pre_llm_call": [our_hook(exe)]}});
        assert_eq!(uninstall_changes(&alone), [Change::Unset(HOOKS_KEY)]);
        assert_eq!(uninstall_changes(&json!({})), []);
    }

    #[test]
    fn the_output_limit_is_raised_to_a_session_budget_above_its_default() {
        let limits = Limits {
            session_start_max_bytes: 2 * DEFAULT_SPILL as usize,
            ..limits()
        };
        let changes = setup_changes(&json!({}), Path::new("/pp"), &limits);
        assert!(changes.contains(&Change::Set(SPILL_KEY, json!(2 * DEFAULT_SPILL))));
    }
}
