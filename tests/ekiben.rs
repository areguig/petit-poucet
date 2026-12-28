// The Ekiben widget reads the vault's files itself: what it counts must match what petit-poucet counts.
#![cfg(target_os = "macos")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{FIXTURE, copy_dir, petit_poucet, session_start, start, stdout};
use serde_json::{Value, json};
use tempfile::TempDir;

const SCRIPT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ekiben/run.js");
const CLEANUP_DUE: &str = "Ask your agent to tidy your memory";

fn widget_with(home: &Path, params: Value) -> Value {
    let output = Command::new("/usr/bin/osascript")
        .args(["-l", "JavaScript", SCRIPT, &params.to_string()])
        .env("HOME", home)
        .env("CFFIXED_USER_HOME", home)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn widget(home: &Path) -> Value {
    widget_with(home, json!({}))
}

fn home_with_vault() -> (TempDir, PathBuf) {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    copy_dir(Path::new(FIXTURE), &vault);
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    (home, vault)
}

fn set_cleanup_reminder_notes(home: &Path, notes: usize) {
    let config = home.join(".config/petit-poucet/config.toml");
    let text = fs::read_to_string(&config).unwrap();
    let changed = text.replace(
        "cleanup_reminder_notes = 30",
        &format!("cleanup_reminder_notes = {notes}"),
    );
    assert_ne!(text, changed);
    fs::write(&config, changed).unwrap();
}

fn record_cleanup(vault: &Path, days_ago: i64) {
    let at = jiff::Timestamp::now() - jiff::SignedDuration::from_hours(24 * days_ago);
    fs::write(vault.join(".last-cleanup"), format!("{at:.9}\n")).unwrap();
}

fn edit_every_preference(vault: &Path) {
    for entry in fs::read_dir(vault.join("Preferences")).unwrap() {
        let path = entry.unwrap().path();
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text).unwrap();
    }
}

#[test]
fn a_cleanup_is_due_in_the_widget_when_session_start_says_so() {
    let (home, vault) = home_with_vault();
    let agree = |due: bool| {
        let shown = widget(home.path());
        let (context, message) = session_start(home.path(), "copilot");
        let said = format!("{context}{message}").contains("a memory cleanup is due");
        assert_eq!(said, due, "{context}{message}");
        assert_eq!(shown["state"] == CLEANUP_DUE, due, "{shown}");
        assert_eq!(shown["status"] == "warn", due, "{shown}");
    };
    agree(false);
    set_cleanup_reminder_notes(home.path(), 1);
    agree(true);
    record_cleanup(&vault, 0);
    agree(false);
    edit_every_preference(&vault);
    agree(true);
}

#[test]
fn a_cleanup_is_due_in_the_widget_after_a_long_time_without_one() {
    let (home, vault) = home_with_vault();
    record_cleanup(&vault, 30);
    assert_eq!(widget(home.path())["status"], "ok");
    record_cleanup(&vault, 31);
    assert_eq!(widget(home.path())["state"], CLEANUP_DUE);
    let (context, message) = session_start(home.path(), "copilot");
    assert!(format!("{context}{message}").contains("a memory cleanup is due"));
}

#[test]
fn the_widget_counts_the_notes_and_the_reads_petit_poucet_records() {
    let (home, _vault) = home_with_vault();
    set_cleanup_reminder_notes(home.path(), 5);
    let before = widget(home.path());
    let (context, message) = session_start(home.path(), "copilot");
    let notes = before["tiles"][0]["value"].as_str().unwrap();
    assert!(
        format!("{context}{message}").contains(&format!("({notes} notes, never cleaned up)")),
        "{notes}: {context}{message}"
    );

    let (mut serve, mut client, _) = start(home.path());
    let (is_error, text) = client.call(
        "memory_read",
        json!({"path": "Preferences/never-read-secrets"}),
    );
    assert!(!is_error, "{text}");
    drop(client);
    serve.wait().unwrap();
    assert_eq!(before["value"], 0);
    assert_eq!(widget(home.path())["value"], 1);
}

fn doctor(home: &Path) -> String {
    let output = petit_poucet(home).arg("doctor").output().unwrap();
    stdout(&output)
}

#[test]
fn sync_conflicts_are_counted_wherever_petit_poucet_finds_them() {
    let (home, vault) = home_with_vault();
    let before = widget(home.path());
    let mark = ".sync-conflict-20261026-101112-ABCDEF7";
    fs::create_dir_all(vault.join(".obsidian")).unwrap();
    fs::write(vault.join(format!(".obsidian/app{mark}.json")), "x").unwrap();
    fs::write(vault.join(format!("Preferences/.x{mark}.md")), "x").unwrap();
    assert_eq!(widget(home.path()), before, "hidden files don't count");
    for (count, copy) in [
        format!("Index{mark}.md"),
        format!("{mark}.last-cleanup"),
        format!("Preferences/x{mark}.md"),
    ]
    .iter()
    .enumerate()
    {
        fs::write(vault.join(copy), "x").unwrap();
        let count = (count + 1).to_string();
        let shown = widget(home.path());
        assert_eq!(shown["status"], "warn", "{copy}");
        assert_eq!(
            shown["rows"][0],
            json!({"label": "Sync conflicts", "value": count, "status": "warn"})
        );
        assert_eq!(shown["tiles"][0], before["tiles"][0], "{copy}");
        let said = doctor(home.path());
        assert!(
            said.lines()
                .any(|l| l.starts_with("sync conflicts: ") && l.contains(&format!(": {count}"))),
            "{said}"
        );
    }
}

#[test]
fn only_files_petit_poucet_loads_as_notes_are_counted() {
    let (home, vault) = home_with_vault();
    set_cleanup_reminder_notes(home.path(), 1);
    let agree = || {
        let shown = widget(home.path());
        let notes: usize = shown["tiles"][0]["value"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let (context, message) = session_start(home.path(), "copilot");
        assert!(
            format!("{context}{message}").contains(&format!("({notes} notes, never cleaned up)")),
            "{notes}: {context}{message}"
        );
        notes
    };
    let before = agree();
    fs::create_dir_all(vault.join("Topics/x/nested")).unwrap();
    for stray in ["Topics/x/nested/deep.md", "Topics/stray.md", "Stray.md"] {
        fs::write(vault.join(stray), "x").unwrap();
    }
    assert_eq!(agree(), before);
    fs::write(vault.join("Topics/x/_project.md"), "x").unwrap();
    assert_eq!(agree(), before + 1);
}

// Session start alone knows what fits its byte budget (it depends on the project).
#[test]
fn the_widget_claims_nothing_when_only_the_byte_budget_overflows() {
    let (home, vault) = home_with_vault();
    let config = home.path().join(".config/petit-poucet/config.toml");
    let text = fs::read_to_string(&config).unwrap();
    let tight = text.replace(
        "session_start_max_bytes = 8000",
        "session_start_max_bytes = 2000",
    );
    assert_ne!(text, tight);
    fs::write(&config, tight).unwrap();
    record_cleanup(&vault, 0);
    let note = fs::read_to_string(vault.join("Preferences/never-read-secrets.md")).unwrap();
    for i in 0..20 {
        fs::write(vault.join(format!("Preferences/extra-{i}.md")), &note).unwrap();
    }
    let (context, message) = session_start(home.path(), "claude");
    assert!(
        format!("{context}{message}").contains("overflow its 2000-byte budget"),
        "{context}{message}"
    );
    let shown = widget(home.path());
    assert_eq!(shown["status"], "ok");
    assert_eq!(shown.get("state"), None, "{shown}");
}

#[test]
fn the_widget_says_why_it_has_nothing_to_show() {
    let home = TempDir::new().unwrap();
    assert_eq!(widget(home.path())["state"], "Not set up");
    let empty = json!({"vault": home.path()});
    assert_eq!(widget_with(home.path(), empty)["state"], "No notes yet");
    let missing = json!({"vault": home.path().join("missing")});
    assert_eq!(
        widget_with(home.path(), missing)["state"],
        "Vault not found"
    );
}
