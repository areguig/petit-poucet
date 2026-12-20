use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use crate::{edit, note};

const SERVER: &str = "petit-poucet";
const EXTENSION: &str = include_str!("../plugins/omp.js");
const EXTENSION_EXE: &str = "__PETIT_POUCET__";
// Lets the extension draw memory work as one row or nothing (#260); off by default in omp.
const PRESENTERS: &str = "extensionRenderers.transcriptPresenters";

pub fn dir(home: &Path) -> PathBuf {
    home.join(".omp/agent")
}

fn extension_file(dir: &Path) -> PathBuf {
    dir.join(format!("extensions/{SERVER}.js"))
}

// A JSON string is a valid JavaScript string, quotes and backslashes of Windows paths included.
fn extension(exe: &Path) -> String {
    let quoted = serde_json::to_string(&exe.display().to_string()).unwrap();
    EXTENSION.replace(EXTENSION_EXE, &quoted)
}

// The file omp loads and `omp config set` writes back: config.yml, else config.yaml.
fn config_file(dir: &Path) -> PathBuf {
    ["config.yml", "config.yaml"]
        .map(|name| dir.join(name))
        .into_iter()
        .find(|file| file.is_file())
        .unwrap_or_else(|| dir.join("config.yml"))
}

// Without a YAML config, omp first moves these older settings into one, so the user's choice can't be read beforehand.
fn unmigrated_settings(dir: &Path, config: &Path) -> Option<PathBuf> {
    match config.is_file() {
        true => None,
        false => ["settings.json", "agent.db"]
            .map(|name| dir.join(name))
            .into_iter()
            .find(|file| file.exists()),
    }
}

// Only read here: omp writes its own file through `omp config set`. None when the user never set it.
fn presenters_setting(file: &Path) -> Result<Option<bool>, String> {
    let config = match fs::read_to_string(file) {
        Ok(text) if text.trim().is_empty() => json!({}),
        Ok(text) => {
            note::parse_yaml::<Value>(&text).map_err(|e| format!("{}: {e}", file.display()))?
        }
        Err(e) if e.kind() == ErrorKind::NotFound => json!({}),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    // omp quarantines a config whose root isn't a mapping, and `config set` replaces a parent that isn't one or a
    // value of another type: only a missing or null key is unset.
    let invalid = |what: &str| Err(format!("{}: {what}", file.display()));
    let parent = match &config {
        Value::Null => return Ok(None),
        Value::Object(root) => match root.get("extensionRenderers") {
            None | Some(Value::Null) => return Ok(None),
            Some(Value::Object(parent)) => parent,
            Some(_) => return invalid("extensionRenderers is not a mapping"),
        },
        _ => return invalid("not a mapping"),
    };
    match parent.get("transcriptPresenters") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(on)) => Ok(Some(*on)),
        Some(_) => invalid("transcriptPresenters is not true or false"),
    }
}

// The compact memory rows after setup: on, off as the user chose, or not turned on for a reason.
enum Rows {
    On,
    Off,
    NotOn(String),
}

// PI_CODING_AGENT_DIR keeps omp on `dir`, so a test's setup never changes the user's own omp; a named profile would
// take precedence over it. An empty working folder keeps omp from loading, and quarantining, the caller's project config.
fn enable_presenters(dir: &Path, file: &Path) -> Result<(), String> {
    if let Ok(old) = fs::read_to_string(file) {
        edit::back_up(file, &old)?;
    }
    let outside = tempfile::tempdir().map_err(|e| e.to_string())?;
    let out = Command::new("omp")
        .args(["config", "set", PRESENTERS, "true"])
        .current_dir(outside.path())
        .env("PI_CODING_AGENT_DIR", dir)
        .env_remove("OMP_PROFILE")
        .env_remove("PI_PROFILE")
        .output()
        .map_err(|e| format!("can't run `omp`: {e}"))?;
    match out.status.success() {
        true => Ok(()),
        false => Err(format!(
            "`omp config set {PRESENTERS}` failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )),
    }
}

pub fn setup(dir: &Path, exe: &Path) -> Result<String, String> {
    let mcp_file = dir.join("mcp.json");
    let mut mcp = edit::read_json(&mcp_file)?;
    if !mcp["mcpServers"].is_object() {
        mcp["mcpServers"] = json!({});
    }
    mcp["mcpServers"][SERVER] = json!({"command": exe.display().to_string(), "args": ["serve"]});
    let mut changed =
        edit::write_json(&mcp_file, &mcp)? | edit::replace(&extension_file(dir), &extension(exe))?;
    // The setting is optional: an omp without it, or with a config.yml we can't read, still gets the memory.
    let config = config_file(dir);
    let rows = match unmigrated_settings(dir, &config) {
        Some(old) => Rows::NotOn(format!(
            "left as it is: omp hasn't moved {} to config.yml yet; `omp config set {PRESENTERS} true` turns it on",
            old.display()
        )),
        None => match presenters_setting(&config) {
            Ok(Some(true)) => Rows::On,
            Ok(Some(false)) => Rows::Off,
            Ok(None) => {
                changed = true;
                enable_presenters(dir, &config).map_or_else(Rows::NotOn, |()| Rows::On)
            }
            Err(e) => Rows::NotOn(format!("left as it is: {e}")),
        },
    };
    let wired = "set up (MCP server in mcp.json, extension in extensions/petit-poucet.js";
    Ok(match (changed, rows) {
        (_, Rows::NotOn(why)) => format!("{wired}); memory work drawn in full: {why}"),
        (false, _) => "already set up".to_string(),
        (true, Rows::On) => format!("{wired}, compact memory rows in config.yml)"),
        (true, Rows::Off) => format!("{wired}); memory work drawn in full, as omp's config sets"),
    })
}

pub fn check(dir: &Path) -> Result<(String, bool), String> {
    let mcp = edit::read_json(&dir.join("mcp.json"))?;
    let mut missing = Vec::new();
    match mcp["mcpServers"][SERVER]["command"].as_str() {
        None => missing.push("the MCP server".to_string()),
        Some(path) if !Path::new(path).is_file() => {
            missing.push(format!("{path} (the MCP server's binary)"))
        }
        Some(_) => {}
    }
    if !extension_file(dir).is_file() {
        missing.push("the extension".to_string());
    }
    Ok(match missing.is_empty() {
        true => ("set up".to_string(), true),
        false => (
            format!(
                "missing {}: run `petit-poucet setup --agent omp`",
                missing.join(", ")
            ),
            false,
        ),
    })
}

pub fn uninstall(dir: &Path) -> Result<String, String> {
    let mcp_file = dir.join("mcp.json");
    let mut mcp = edit::read_json(&mcp_file)?;
    let had_server = mcp
        .pointer_mut("/mcpServers")
        .and_then(Value::as_object_mut)
        .is_some_and(|servers| servers.remove(SERVER).is_some());
    let mut changed = false;
    if had_server {
        edit::drop_if_empty(&mut mcp, "mcpServers");
        changed |= edit::write_json(&mcp_file, &mcp)?;
    }
    let extension = extension_file(dir);
    if extension.is_file() {
        fs::remove_file(&extension).map_err(|e| format!("{}: {e}", extension.display()))?;
        changed = true;
    }
    Ok(match changed {
        true => "removed (MCP server and extension)".to_string(),
        false => "nothing to remove".to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(dir: &Path) -> serde_json::Value {
        serde_json::from_str(&fs::read_to_string(dir.join("mcp.json")).unwrap()).unwrap()
    }

    // Already set, so setup runs no `omp`: the agent check covers `omp config set` with the real omp.
    fn presenters_on(dir: &Path) {
        fs::write(
            dir.join("config.yml"),
            "extensionRenderers:\n  transcriptPresenters: true\n",
        )
        .unwrap();
    }

    #[test]
    fn reads_the_presenters_setting_only_when_the_user_set_it() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let file = dir.join("config.yml");
        assert_eq!(presenters_setting(&file).unwrap(), None);
        fs::write(&file, "theme:\n  dark: x\n").unwrap();
        assert_eq!(presenters_setting(&file).unwrap(), None);
        fs::write(
            dir.join("config.yml"),
            "extensionRenderers:\n  transcriptPresenters: false\n",
        )
        .unwrap();
        assert_eq!(presenters_setting(&file).unwrap(), Some(false));
        presenters_on(dir);
        assert_eq!(presenters_setting(&file).unwrap(), Some(true));
    }

    // omp falls back to config.yaml, and `omp config set` writes to the file it loaded.
    #[test]
    fn setup_leaves_presenters_turned_off_in_config_yaml() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let off = "extensionRenderers:\n  transcriptPresenters: false\n";
        fs::write(dir.join("config.yaml"), off).unwrap();
        setup(dir, Path::new("/opt/pp/petit-poucet")).unwrap();
        assert_eq!(fs::read_to_string(dir.join("config.yaml")).unwrap(), off);
        assert!(!dir.join("config.yml").exists());
    }

    #[test]
    fn a_config_that_cannot_be_read_is_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("config.yml")).unwrap();
        assert!(presenters_setting(&config_file(tmp.path())).is_err());
    }

    #[test]
    fn setup_leaves_presenters_the_user_turned_off() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let off = "extensionRenderers:\n  transcriptPresenters: false\n";
        fs::write(dir.join("config.yml"), off).unwrap();
        let reply = setup(dir, Path::new("/opt/pp/petit-poucet")).unwrap();
        assert_eq!(
            reply,
            "set up (MCP server in mcp.json, extension in extensions/petit-poucet.js); memory work drawn in full, as omp's config sets"
        );
        assert_eq!(fs::read_to_string(dir.join("config.yml")).unwrap(), off);
        assert_eq!(
            setup(dir, Path::new("/opt/pp/petit-poucet")).unwrap(),
            "already set up"
        );
    }

    // `omp config set` would replace these: a parent that isn't a mapping, a value that isn't true or false.
    #[test]
    fn setup_leaves_a_malformed_presenters_setting_in_place() {
        for (config, why) in [
            (
                "extensionRenderers: compact\n",
                "extensionRenderers is not a mapping",
            ),
            (
                "extensionRenderers:\n  transcriptPresenters: \"false\"\n",
                "transcriptPresenters is not true or false",
            ),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path();
            fs::write(dir.join("config.yml"), config).unwrap();
            let reply = setup(dir, Path::new("/opt/pp/petit-poucet")).unwrap();
            assert!(reply.ends_with(&format!("config.yml: {why}")), "{reply}");
            assert_eq!(fs::read_to_string(dir.join("config.yml")).unwrap(), config);
            assert!(extension_file(dir).is_file());
        }
    }

    // omp renames a config whose root is a list or a scalar to config.yml.broken-*, so setup doesn't run it then.
    #[test]
    fn setup_leaves_a_config_that_is_not_a_mapping_in_place() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let list = "- a\n- b\n";
        fs::write(dir.join("config.yml"), list).unwrap();
        let reply = setup(dir, Path::new("/opt/pp/petit-poucet")).unwrap();
        assert!(reply.ends_with("config.yml: not a mapping"), "{reply}");
        assert_eq!(fs::read_to_string(dir.join("config.yml")).unwrap(), list);
        assert!(extension_file(dir).is_file());
    }

    // Without a YAML config, omp would first migrate these, then `omp config set` would overwrite their opt-out.
    #[test]
    fn setup_leaves_presenters_alone_while_older_settings_await_migration() {
        for old in ["settings.json", "agent.db"] {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path();
            let bytes = r#"{"extensionRenderers": {"transcriptPresenters": false}}"#;
            fs::write(dir.join(old), bytes).unwrap();
            let reply = setup(dir, Path::new("/opt/pp/petit-poucet")).unwrap();
            assert!(
                reply.contains("memory work drawn in full: left as it is: omp hasn't moved ")
                    && reply.ends_with(&format!(
                        "{old} to config.yml yet; `omp config set {PRESENTERS} true` turns it on"
                    )),
                "{reply}"
            );
            assert_eq!(fs::read_to_string(dir.join(old)).unwrap(), bytes);
            assert!(!dir.join("config.yml").exists());
            assert!(extension_file(dir).is_file());
        }
    }

    #[test]
    fn setup_wires_the_memory_and_leaves_a_config_it_cannot_read() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let broken = "extensionRenderers: [unclosed\n";
        fs::write(dir.join("config.yml"), broken).unwrap();
        let reply = setup(dir, Path::new("/opt/pp/petit-poucet")).unwrap();
        assert!(
            reply.starts_with("set up (MCP server in mcp.json, extension in extensions/petit-poucet.js); memory work drawn in full: left as it is: "),
            "{reply}"
        );
        assert_eq!(fs::read_to_string(dir.join("config.yml")).unwrap(), broken);
        assert!(extension_file(dir).is_file());
        let mcp = edit::read_json(&dir.join("mcp.json")).unwrap();
        assert_eq!(mcp["mcpServers"][SERVER]["command"], "/opt/pp/petit-poucet");
    }

    #[test]
    fn setup_adds_its_entries_and_keeps_everything_else() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::write(
            dir.join("mcp.json"),
            r#"{"disabledServers": ["x"], "mcpServers": {"other": {"url": "http://localhost:1"}}}"#,
        )
        .unwrap();
        presenters_on(dir);
        let exe = Path::new(r"C:\Users\a b\petit-poucet.exe");

        assert!(setup(dir, exe).unwrap().starts_with("set up"));
        let mcp = read(dir);
        assert_eq!(mcp["disabledServers"], json!(["x"]));
        assert_eq!(mcp["mcpServers"]["other"]["url"], "http://localhost:1");
        assert_eq!(
            mcp["mcpServers"]["petit-poucet"],
            json!({"command": r"C:\Users\a b\petit-poucet.exe", "args": ["serve"]})
        );
        assert!(edit::backup_path(&dir.join("mcp.json")).is_file());
        let extension = fs::read_to_string(extension_file(dir)).unwrap();
        assert!(extension.contains(r#"const EXE = "C:\\Users\\a b\\petit-poucet.exe";"#));
        assert!(!extension.contains(EXTENSION_EXE));

        assert_eq!(setup(dir, exe).unwrap(), "already set up");
    }

    #[test]
    fn check_names_what_is_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        assert_eq!(
            check(dir).unwrap(),
            (
                "missing the MCP server, the extension: run `petit-poucet setup --agent omp`"
                    .to_string(),
                false
            )
        );
        let exe = dir.join("petit-poucet");
        fs::write(&exe, "").unwrap();
        presenters_on(dir);
        setup(dir, &exe).unwrap();
        assert_eq!(check(dir).unwrap(), ("set up".to_string(), true));
        fs::remove_file(extension_file(dir)).unwrap();
        assert!(!check(dir).unwrap().1);
    }

    #[test]
    fn uninstall_removes_only_its_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("mcp.json"), r#"{"disabledServers": ["x"]}"#).unwrap();
        presenters_on(dir);
        setup(dir, Path::new("/opt/pp/petit-poucet")).unwrap();

        assert_eq!(
            uninstall(dir).unwrap(),
            "removed (MCP server and extension)"
        );
        assert_eq!(read(dir), json!({"disabledServers": ["x"]}));
        assert!(!extension_file(dir).exists());
        assert_eq!(uninstall(dir).unwrap(), "nothing to remove");
    }
}
