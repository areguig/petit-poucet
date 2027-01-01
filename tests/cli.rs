mod common;

use std::fs::{self, OpenOptions};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use common::{FIXTURE, copy_dir, git_log, petit_poucet, stdout};
use tempfile::TempDir;

#[test]
fn check_reports_every_bad_note_of_the_fixture() {
    let home = TempDir::new().unwrap();
    let output = petit_poucet(home.path())
        .env("PETIT_POUCET_VAULT", FIXTURE)
        .arg("check")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(
        stdout(&output),
        "\
Index.md: error: does not list [[Projects/beta/too-long]]
Index.md: error: lists missing note [[Preferences/deleted-note]]
Preferences/bad-type.md: error: frontmatter: line 1 column 7: unknown variant `opinion`, expected one of user, feedback, project, reference
Preferences/no-summary.md: error: missing summary
Preferences/user-commits-themselves.md: warning: file name no longer matches the title: rename it with memory_move to Preferences/commit-rules
Preferences/wrong-scope.md: error: scope is `alpha`, expected `all repos`
Projects/alpha/_project.md: error: remote github.com/example/alpha is claimed by projects alpha, delta
Projects/alpha/broken-link.md: error: broken link [[Projects/alpha/nowhere]]
Projects/alpha/missing-tag.md: error: tags must include `agent-memory`
Projects/alpha/no-why.md: error: missing **Why:** line
Projects/beta/bad-dates.md: error: updated is before created
Projects/beta/bad-yaml.md: error: frontmatter: line 3 column 10: expected string scalar
Projects/beta/no-frontmatter.md: error: frontmatter: no frontmatter
Projects/beta/secret.md: error: looks like a secret (AWS access key)
Projects/beta/too-long.md: warning: longer than 1500 characters: one short fact per note
Projects/beta/too-long.md: warning: summary over 200 characters: one short fact per note, split or shorten it
Projects/delta/_project.md: error: remote github.com/example/alpha is claimed by projects alpha, delta
Projects/gamma/_project.md: error: missing
Topics/homelab/wrong-scope.md: error: scope is `all repos`, expected `homelab`
Topics/homelab/wrong-scope.md: warning: near-duplicate of [[Preferences/wrong-scope]]: merge them if they say the same
scratch.md: error: not in Preferences/, Projects/<project>/ or Topics/<topic>/
notes: 20, errors: 17, warnings: 4
"
    );
}

// A hand-edited note never went through memory_save: check names the rules it broke, and rewrites nothing (#287).
// A project whose key is no slug stays clean: memory_save names a project after the repo's own folder (#293).
#[test]
fn check_reports_the_invariants_a_hand_edited_note_can_break() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    copy_dir(
        &Path::new(FIXTURE).with_file_name("note-invariants"),
        &vault,
    );
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();

    let notes = |root: &Path| {
        let mut found: Vec<(String, String)> = walkdir::WalkDir::new(root)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|e| e == "md"))
            .map(|entry| {
                (
                    entry.path().display().to_string(),
                    fs::read_to_string(entry.path()).unwrap(),
                )
            })
            .collect();
        found.sort();
        found
    };
    let before = notes(&vault);

    let output = petit_poucet(home.path()).arg("check").output().unwrap();
    assert!(!output.status.success());
    assert_eq!(
        stdout(&output),
        "\
Preferences/when-two-lines.md: error: applies_when must be one line
Projects/app/when-on-a-project-note.md: error: applies_when is only for preferences (scope `all repos`)
Topics/Bad Topic/nas-backup.md: error: topic key `Bad Topic` must be lowercase letters, digits and hyphens
notes: 6, errors: 3, warnings: 0
"
    );
    assert_eq!(notes(&vault), before, "check only reports");
}

// Two rules opening a hand-edited index are not its header: the entry between them is still checked (#276).
#[test]
fn check_reports_a_stale_index_entry_between_two_rules() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    fs::write(
        vault.join("Index.md"),
        "---\n\n- [[Preferences/gone]] — an old note\n\n---\n\n# Agent memory index\n",
    )
    .unwrap();

    let check = petit_poucet(home.path())
        .env("PETIT_POUCET_VAULT", &vault)
        .arg("check")
        .output()
        .unwrap();
    assert_eq!(
        stdout(&check),
        "Index.md: error: lists missing note [[Preferences/gone]]\nnotes: 0, errors: 1, warnings: 0\n"
    );
}

// `[[ ]]` inside a code span, a fence or an indented block is not a link, whatever it looks like (#276).
#[test]
fn check_reads_no_link_inside_code() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    fs::create_dir_all(vault.join("Preferences")).unwrap();
    fs::write(
        vault.join("Preferences/bash-tests.md"),
        concat!(
            "---\ntype: feedback\nscope: all repos\nsummary: bash tests\ncreated: 2026-09-14\ntags: [agent-memory]\n---\n\n",
            "# Bash tests\n\n",
            "Use `[[ -n \"$x\" ]]` in bash, not `[ ]`.\n\n",
            "```sh\n[[ -n \"$x\" ]]\n[[Preferences/gone#Heading|alias]]\n```\n\n",
            "    [[Preferences/gone#Heading|alias]]\n\n",
            "See [[Preferences/gone#Heading|alias]].\n\n",
            "**Why:** the user said so on 2026-09-14.\n",
            "**How to apply:** every session.\n"
        ),
    )
    .unwrap();
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();

    let check = petit_poucet(home.path())
        .env("PETIT_POUCET_VAULT", &vault)
        .arg("check")
        .output()
        .unwrap();
    assert_eq!(
        stdout(&check),
        "Preferences/bash-tests.md: error: broken link [[Preferences/gone]]\nnotes: 1, errors: 1, warnings: 0\n"
    );
}

#[test]
fn check_reports_near_duplicates_by_meaning_words_in_each_note_language() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    copy_dir(
        &Path::new(FIXTURE).with_file_name("near-duplicates"),
        &vault,
    );
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    let output = petit_poucet(home.path()).arg("check").output().unwrap();
    assert_eq!(
        stdout(&output),
        "\
Topics/notes/recette-par-branche.md: warning: file name no longer matches the title: rename it with memory_move to Topics/notes/deploiement-en-recette
Topics/notes/recette-par-branche.md: warning: near-duplicate of [[Topics/notes/deploiement-recette]]: merge them if they say the same
notes: 5, errors: 0, warnings: 2
"
    );
}

#[test]
fn check_without_a_configured_vault_says_how_to_create_one() {
    let home = TempDir::new().unwrap();
    let output = petit_poucet(home.path()).arg("check").output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("run `petit-poucet init <path>`"));
}

#[test]
fn init_creates_a_valid_vault_a_config_and_a_commit() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();

    assert!(vault.join("Preferences").is_dir() && vault.join("Projects").is_dir());
    let config = fs::read_to_string(home.path().join(".config/petit-poucet/config.toml")).unwrap();
    let vault = dunce::canonicalize(vault).unwrap();
    let config: toml::Table = toml::from_str(&config).unwrap();
    assert_eq!(config["vault"].as_str(), vault.to_str());
    assert_eq!(config["git_autocommit"].as_bool(), Some(true));
    assert_eq!(git_log(&vault), "init: vault\n");

    let output = petit_poucet(home.path()).arg("check").output().unwrap();
    assert!(output.status.success());
    assert_eq!(stdout(&output), "notes: 0, errors: 0, warnings: 0\n");
}

#[test]
fn init_on_an_existing_vault_regenerates_the_index_and_keeps_the_notes() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    copy_dir(Path::new(FIXTURE), &vault);
    let note = vault.join("Preferences/user-commits-themselves.md");
    let before = fs::read_to_string(&note).unwrap();

    for _ in 0..2 {
        petit_poucet(home.path())
            .args(["init", vault.to_str().unwrap()])
            .assert()
            .success();
    }

    assert_eq!(fs::read_to_string(&note).unwrap(), before);
    let index = fs::read_to_string(vault.join("Index.md")).unwrap();
    assert!(index.contains("- [[Projects/beta/too-long]] — several facts in one note"));
    assert!(!index.contains("deleted-note"));
    assert_eq!(
        git_log(&vault),
        "init: vault\n",
        "a second init has nothing to commit"
    );
}

#[test]
fn init_refuses_to_switch_the_configured_vault() {
    let home = TempDir::new().unwrap();
    let init = |name: &str| {
        petit_poucet(home.path())
            .args(["init", home.path().join(name).to_str().unwrap()])
            .output()
            .unwrap()
    };
    assert!(init("first").status.success());
    let second = init("second");
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stderr).contains("already points to"));
}

#[test]
fn env_var_overrides_the_configured_vault() {
    let home = TempDir::new().unwrap();
    petit_poucet(home.path())
        .args(["init", home.path().join("configured").to_str().unwrap()])
        .assert()
        .success();
    let output = petit_poucet(home.path())
        .env("PETIT_POUCET_VAULT", FIXTURE)
        .arg("check")
        .output()
        .unwrap();
    assert!(stdout(&output).ends_with("notes: 20, errors: 17, warnings: 4\n"));
}

#[test]
fn init_does_not_commit_when_autocommit_is_off() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    fs::create_dir(&vault).unwrap();
    let config_dir = home.path().join(".config/petit-poucet");
    fs::create_dir_all(&config_dir).unwrap();
    let vault = dunce::canonicalize(vault).unwrap();
    fs::write(
        config_dir.join("config.toml"),
        format!(
            "vault = {}\ngit_autocommit = false\n",
            toml::Value::from(vault.to_str().unwrap())
        ),
    )
    .unwrap();

    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    assert!(vault.join("Index.md").is_file());
    assert_eq!(git_log(&vault), "");
}

#[test]
fn migrate_upgrades_a_hand_maintained_vault_once() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    copy_dir(&Path::new(FIXTURE).with_file_name("legacy-vault"), &vault);
    let migrate = || {
        petit_poucet(home.path())
            .env("PETIT_POUCET_VAULT", &vault)
            .arg("migrate")
            .output()
            .unwrap()
    };

    let first = migrate();
    assert!(first.status.success());
    assert_eq!(
        stdout(&first),
        format!(
            "migrated {}: 4 summaries added, 2 links rewritten, 2 projects identified\n\
             Projects/beta/unlisted.md: no Index line to take a summary from\n",
            vault.display()
        )
    );
    let read = |path: &str| fs::read_to_string(vault.join(path)).unwrap();
    assert!(
        read("Preferences/commit-rules.md")
            .contains("summary: \"commit locally per step: never push\"")
    );
    assert!(
        read("Preferences/commit-rules.md")
            .contains("[[Projects/alpha/design|the design]] and [[Preferences/setup]]")
    );
    assert!(read("Projects/alpha/design.md").contains("[[Preferences/commit-rules#Details]]"));
    assert!(read("Projects/alpha/setup.md").contains("Ambiguous [[setup]]"));
    assert!(read("Projects/alpha/_project.md").contains("type: project-identity"));
    assert_eq!(
        read(".gitignore"),
        ".obsidian/\n.trash/\n.DS_Store\n.petit-poucet/\n*.sync-conflict-*\n"
    );

    let check = petit_poucet(home.path())
        .env("PETIT_POUCET_VAULT", &vault)
        .arg("check")
        .output()
        .unwrap();
    assert_eq!(
        stdout(&check),
        "Projects/alpha/setup.md: error: broken link [[setup]]\n\
         Projects/beta/unlisted.md: error: missing summary\n\
         notes: 5, errors: 2, warnings: 0\n"
    );

    assert!(
        stdout(&migrate()).contains("0 summaries added, 0 links rewritten, 0 projects identified")
    );
    assert_eq!(git_log(&vault), "migrate: vault\n");
}

// migrate rewrites a short link to its full path and leaves a short link inside code alone (#276).
#[test]
fn migrate_leaves_short_links_inside_code_alone() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    copy_dir(
        &Path::new(FIXTURE).with_file_name("legacy-vault-code"),
        &vault,
    );
    let before = fs::read_to_string(vault.join("Preferences/code.md")).unwrap();

    let output = petit_poucet(home.path())
        .env("PETIT_POUCET_VAULT", &vault)
        .arg("migrate")
        .output()
        .unwrap();
    assert_eq!(
        stdout(&output),
        format!(
            "migrated {}: 2 summaries added, 1 links rewritten, 0 projects identified\n",
            vault.display()
        )
    );
    assert_eq!(
        fs::read_to_string(vault.join("Preferences/code.md")).unwrap(),
        before,
        "a code example keeps the short name byte for byte"
    );
    assert!(
        fs::read_to_string(vault.join("Preferences/prose.md"))
            .unwrap()
            .contains("See [[Preferences/rule]].")
    );
}

#[test]
fn init_waits_for_the_vault_lock_before_loading_notes() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    let prefs = vault.join("Preferences");
    fs::create_dir_all(&prefs).unwrap();
    let tea = prefs.join("tea.md");
    fs::write(
        &tea,
        preference("Tea", "summary: Old tea\n", "Steep the leaves."),
    )
    .unwrap();
    let mut init = petit_poucet(home.path());
    init.arg("init").arg(&vault);

    rebuild_index_under_contention(init, &vault, "# Sentinel\n", || {
        fs::write(
            &tea,
            preference("Tea", "summary: Fresh tea\n", "Steep the leaves."),
        )
        .unwrap();
        fs::write(
            prefs.join("bread.md"),
            preference("Bread", "summary: Fresh bread\n", "Toast the slices."),
        )
        .unwrap();
    });

    assert_rebuilt_index(home.path(), &vault);
}

#[test]
fn migrate_waits_for_the_vault_lock_before_loading_the_index_and_notes() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    let prefs = vault.join("Preferences");
    fs::create_dir_all(&prefs).unwrap();
    let tea = prefs.join("tea.md");
    let original = preference("Tea", "", "Discard the leaves.");
    fs::write(&tea, &original).unwrap();
    let mut migrate = petit_poucet(home.path());
    migrate.env("PETIT_POUCET_VAULT", &vault).arg("migrate");

    rebuild_index_under_contention(
        migrate,
        &vault,
        "# Sentinel\n\n- [[Preferences/tea]] — Old tea\n",
        || {
            assert_eq!(fs::read_to_string(&tea).unwrap(), original);
            fs::write(&tea, preference("Tea", "", "Steep the leaves.")).unwrap();
            fs::write(
                prefs.join("bread.md"),
                preference("Bread", "", "Toast the slices."),
            )
            .unwrap();
            fs::write(
                vault.join("Index.md"),
                "- [[Preferences/bread]] — Fresh bread\n- [[Preferences/tea]] — Fresh tea\n",
            )
            .unwrap();
        },
    );

    let migrated = fs::read_to_string(&tea).unwrap();
    assert!(migrated.contains("Steep the leaves."), "{migrated}");
    assert_rebuilt_index(home.path(), &vault);
}

#[test]
fn migrate_fails_on_a_missing_vault_without_creating_it() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("missing-vault");

    let output = petit_poucet(home.path())
        .env("PETIT_POUCET_VAULT", &vault)
        .arg("migrate")
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("vault not found"));
    assert!(!vault.exists());
}

fn preference(title: &str, summary_line: &str, body: &str) -> String {
    format!(
        "---\ntype: user\nscope: all repos\n{summary_line}created: 2026-12-31\ntags: [agent-memory]\n---\n\n# {title}\n\n{body}\n\n**Why:** synthetic fixture.\n"
    )
}

fn rebuild_index_under_contention(
    mut command: assert_cmd::Command,
    vault: &Path,
    sentinel: &str,
    change_fixture: impl FnOnce(),
) {
    let index = vault.join("Index.md");
    let state = vault.join(".petit-poucet");
    fs::create_dir(&state).unwrap();
    fs::write(&index, sentinel).unwrap();

    thread::scope(|scope| {
        let held = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(state.join("lock"))
            .unwrap();
        held.lock().unwrap();
        let running =
            scope.spawn(move || command.timeout(Duration::from_secs(30)).output().unwrap());

        // Creating the state ignore file shows the child reached the lock path, even on a slow runner.
        let lock_started = state.join(".gitignore");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !lock_started.is_file() && !running.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fs::read_to_string(&index).unwrap(), sentinel);
        assert!(
            lock_started.is_file(),
            "the command never reached the vault lock"
        );
        thread::sleep(Duration::from_millis(150));
        assert!(
            !running.is_finished(),
            "the command returned while the vault was locked"
        );
        assert_eq!(fs::read_to_string(&index).unwrap(), sentinel);

        change_fixture();
        drop(held);
        let output = running.join().unwrap();
        assert!(
            output.status.success(),
            "command exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    });
}

fn assert_rebuilt_index(home: &Path, vault: &Path) {
    let index = fs::read_to_string(vault.join("Index.md")).unwrap();
    assert_eq!(
        index
            .lines()
            .filter(|line| line.starts_with("- [["))
            .collect::<Vec<_>>(),
        [
            "- [[Preferences/bread]] — Fresh bread",
            "- [[Preferences/tea]] — Fresh tea",
        ]
    );
    assert!(!index.contains("Sentinel"));
    let check = petit_poucet(home)
        .env("PETIT_POUCET_VAULT", vault)
        .arg("check")
        .timeout(Duration::from_secs(10))
        .output()
        .unwrap();
    assert!(check.status.success());
    assert_eq!(stdout(&check), "notes: 2, errors: 0, warnings: 0\n");
}

// Stop counters go to each test's HOME, under .cache/petit-poucet/stops.
fn hook(home: &Path, args: &[&str], input: &str) -> String {
    stdout(&hook_output(home, home, args, input))
}

fn hook_output(home: &Path, temp: &Path, args: &[&str], input: &str) -> std::process::Output {
    let output = petit_poucet(home)
        .env("TMPDIR", temp)
        .env("TMP", temp)
        .env("TEMP", temp)
        .arg("hook")
        .args(args)
        .write_stdin(input)
        .output()
        .unwrap();
    assert!(output.status.success(), "hooks never fail the session");
    output
}

#[test]
fn session_start_injects_rules_and_the_project_index() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    copy_dir(Path::new(FIXTURE), &vault);
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    let alpha_checkout = home.path().join("alpha");
    fs::create_dir(&alpha_checkout).unwrap();
    let event = serde_json::json!({"cwd": alpha_checkout}).to_string();

    let claude: serde_json::Value = serde_json::from_str(&hook(
        home.path(),
        &["session-start", "--agent", "claude"],
        &event,
    ))
    .unwrap();
    assert_eq!(
        claude["hookSpecificOutput"]["hookEventName"],
        "SessionStart"
    );
    let context = claude["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(
        context.starts_with("Agent memory (petit-poucet)"),
        "{context}"
    );
    assert!(context.contains("Older file-based memory"), "{context}");
    assert!(context.contains("[[user-commits-themselves]]"));
    assert!(context.contains("[[plugin-design]]"));
    assert!(!context.contains("Projects/beta"));
    assert!(!context.contains("[[Topics/"), "topic notes are not loaded");
    // The session counts as a use of its project, in this machine's usage file in the vault (#88).
    let usage = fs::read_dir(vault.join(".usage"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let usage: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(usage.path()).unwrap()).unwrap();
    assert!(usage["projects"]["alpha"].is_string(), "{usage}");
    // And it records where the project is checked out on this machine, outside the synced vault (#23).
    let checkouts: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(vault.join(".petit-poucet/checkouts.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        checkouts["alpha"],
        alpha_checkout.to_str().unwrap(),
        "{checkouts}"
    );
    assert!(
        context.ends_with("memory_index with `topic` lists one): homelab (2)\n"),
        "{context}"
    );

    let copilot: serde_json::Value = serde_json::from_str(&hook(
        home.path(),
        &["session-start", "--agent", "copilot"],
        &event,
    ))
    .unwrap();
    assert_eq!(copilot["additionalContext"].as_str(), Some(context));
    assert_eq!(
        claude["systemMessage"],
        "🪨 petit-poucet · 10 notes loaded (preferences + alpha)"
    );
    assert!(
        copilot.get("systemMessage").is_none(),
        "Copilot has no user message"
    );

    // Past the session budget, the agent gets what fits and the user is told how to shrink memory (#14, #212).
    let config = home.path().join(".config/petit-poucet/config.toml");
    let text = fs::read_to_string(&config).unwrap();
    let max = context.len() - 1;
    let setting = text
        .lines()
        .find(|l| l.starts_with("session_start_max_bytes = "))
        .unwrap();
    fs::write(
        &config,
        text.replace(setting, &format!("session_start_max_bytes = {max}")),
    )
    .unwrap();
    let claude: serde_json::Value = serde_json::from_str(&hook(
        home.path(),
        &["session-start", "--agent", "claude"],
        &event,
    ))
    .unwrap();
    let tight = claude["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(tight.len() <= max, "{} > {max}", tight.len());
    assert!(tight.contains("Not loaded (over the"), "{tight}");
    assert_eq!(
        claude["systemMessage"],
        format!(
            "🪨 petit-poucet · 8 notes loaded (preferences + alpha), 2 notes, the topics list left out of the {max}-byte budget\n\
             🪨 petit-poucet · a memory cleanup is due (this session's notes overflow its {max}-byte budget): ask to tidy your memory"
        )
    );
}

// Memory's purpose, said the same way where agents read it: session start, the stop reminder and the memory skill (#242).
#[test]
fn the_rules_the_reminder_and_the_skill_say_what_memory_is_for() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    let event = serde_json::json!({"cwd": home.path(), "session_id": "purpose-242"}).to_string();
    let start: serde_json::Value = serde_json::from_str(&hook(
        home.path(),
        &["session-start", "--agent", "claude"],
        &event,
    ))
    .unwrap();
    let rules = start["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap()
        .to_string();
    // The reminder comes at the third stop.
    let mut reminder = String::new();
    for _ in 0..3 {
        reminder = hook(home.path(), &["stop", "--agent", "claude"], &event);
    }
    let skill =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("skills/memory/SKILL.md"))
            .unwrap();
    for (name, text) in [("rules", rules), ("reminder", reminder), ("skill", skill)] {
        for part in [
            "a later session will use",
            "no file, git history or command shows again",
            "go-ahead for one action",
        ] {
            assert!(text.contains(part), "{name} lacks {part:?}: {text}");
        }
    }
}

#[test]
fn session_start_ignores_a_project_of_another_repo_with_the_same_folder_name() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    copy_dir(Path::new(FIXTURE), &vault);
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    // The fixture's `alpha` is github.com/example/alpha.
    let other_alpha = home.path().join("alpha");
    fs::create_dir(&other_alpha).unwrap();
    for args in [
        &["init", "--quiet"][..],
        &[
            "remote",
            "add",
            "origin",
            "git@gitlab.com:someone-else/alpha.git",
        ],
    ] {
        let status = common::git_command(&other_alpha)
            .args(args)
            .status()
            .unwrap();
        assert!(status.success());
    }
    let event = serde_json::json!({"cwd": other_alpha}).to_string();
    let claude: serde_json::Value = serde_json::from_str(&hook(
        home.path(),
        &["session-start", "--agent", "claude"],
        &event,
    ))
    .unwrap();
    let context = claude["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(!context.contains("Projects/alpha"), "{context}");
    assert!(
        claude["systemMessage"]
            .as_str()
            .unwrap()
            .ends_with("(preferences)")
    );
}

// Two SSH endpoints on one host that differ only by port are two repos (#182).
#[test]
fn session_start_tells_ssh_ports_apart() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    copy_dir(Path::new(FIXTURE), &vault);
    write(
        &vault,
        "Projects/app/_project.md",
        "---\ntype: project-identity\nremotes: [\"ssh://git@git.example.test:2222/team/app.git\"]\nfolders: [app-2222]\n---\n",
    );
    write(
        &vault,
        "Projects/app/port-rule.md",
        "---\ntype: project\nscope: app\nsummary: the app on port 2222\ncreated: 2026-10-30\n---\n\n# Port rule\n",
    );
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    let loads_app = |port: &str| {
        let checkout = home.path().join(format!("checkout-{port}"));
        fs::create_dir(&checkout).unwrap();
        let remote = format!("ssh://git@git.example.test:{port}/team/app.git");
        for args in [
            &["init", "--quiet"][..],
            &["remote", "add", "origin", &remote],
        ] {
            let status = common::git_command(&checkout).args(args).status().unwrap();
            assert!(status.success());
        }
        let event = serde_json::json!({"cwd": checkout}).to_string();
        let claude: serde_json::Value = serde_json::from_str(&hook(
            home.path(),
            &["session-start", "--agent", "claude"],
            &event,
        ))
        .unwrap();
        let context = claude["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .to_string();
        context.contains("[[port-rule]]")
    };
    assert!(!loads_app("2223"));
    assert!(loads_app("2222"));
}

// Syncthing drops files into the vault without petit-poucet: session start indexes and commits them, and names conflicts (#81).
#[test]
fn session_start_catches_up_with_files_synced_in() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    copy_dir(Path::new(FIXTURE), &vault);
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    fs::write(
        vault.join("Preferences/synced-in.md"),
        "---\ntype: user\nscope: all repos\nsummary: arrived from the laptop\ncreated: 2026-10-26\ntags: [agent-memory]\n---\n**Why:** x\n",
    )
    .unwrap();
    let copy = "Preferences/synced-in.sync-conflict-20261026-101112-ABCDEF7.md";
    fs::write(vault.join(copy), "older version\n").unwrap();

    let reply: serde_json::Value = serde_json::from_str(&hook(
        home.path(),
        &["session-start", "--agent", "claude"],
        "{}",
    ))
    .unwrap();
    let context = reply["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(context.contains("arrived from the laptop"), "{context}");
    assert!(
        context.contains(&format!(
            "- {copy} (older copy of Preferences/synced-in.md)"
        )),
        "the agent is told: {context}"
    );
    assert!(
        reply["systemMessage"]
            .as_str()
            .unwrap()
            .contains("1 note has a sync conflict: ask your agent to merge it"),
        "{reply}"
    );
    assert!(
        git_log(&vault).starts_with("sync: notes changed outside petit-poucet\ninit: vault\n"),
        "{}",
        git_log(&vault)
    );

    let check = petit_poucet(home.path()).arg("check").output().unwrap();
    assert!(!check.status.success());
    assert!(
        stdout(&check).contains(&format!(
            "{copy}: error: older sync conflict copy of Preferences/synced-in.md"
        )),
        "{}",
        stdout(&check)
    );
}

// Two machines changed a project's identity at once: session start keeps the remotes and folders of both, which the
// memory tools could not, and `check` says how to finish a copy it can't read (#153).
#[test]
fn session_start_merges_a_project_identity_conflict() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    copy_dir(Path::new(FIXTURE), &vault);
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    let alpha = "Projects/alpha/_project.sync-conflict-20261026-101112-ABCDEF7.md";
    fs::write(
        vault.join(alpha),
        "---\ntype: project-identity\nremotes: [github.com/example/alpha, gitlab.com/example/alpha-mirror]\nfolders: [alpha, alpha-old]\n---\n",
    )
    .unwrap();
    let beta = "Projects/beta/_project.sync-conflict-20261026-101112-ABCDEF7.md";
    fs::write(vault.join(beta), "half written").unwrap();

    let reply = hook(home.path(), &["session-start", "--agent", "claude"], "{}");
    assert!(!reply.contains("sync conflict"), "{reply}");
    let identity = fs::read_to_string(vault.join("Projects/alpha/_project.md")).unwrap();
    assert!(
        identity.contains("gitlab.com/example/alpha-mirror") && identity.contains("alpha-old"),
        "{identity}"
    );
    assert!(!vault.join(alpha).exists());
    assert!(
        git_log(&vault).starts_with("sync: notes changed outside petit-poucet\n"),
        "{}",
        git_log(&vault)
    );

    let check = petit_poucet(home.path()).arg("check").output().unwrap();
    let out = stdout(&check);
    assert!(!check.status.success());
    assert!(
        out.contains(&format!("{beta}: error: sync conflict copy of Projects/beta/_project.md that petit-poucet could not merge: copy the remotes and folders it adds into Projects/beta/_project.md by hand, then delete the copy")),
        "{out}"
    );
    assert!(!out.contains(alpha), "{out}");
}

// A cleanup that is due is announced at session start, to the user or through the agent, until one is done (#84).
#[test]
fn session_start_reminds_of_a_due_cleanup() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    copy_dir(Path::new(FIXTURE), &vault);
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    let config = home.path().join(".config/petit-poucet/config.toml");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(
        &config,
        text.replace("cleanup_reminder_notes = 30", "cleanup_reminder_notes = 5"),
    )
    .unwrap();
    let start = |agent: &str| -> serde_json::Value {
        serde_json::from_str(&hook(
            home.path(),
            &["session-start", "--agent", agent],
            "{}",
        ))
        .unwrap()
    };
    let due = "a memory cleanup is due (20 notes, never cleaned up): ask to tidy your memory";

    let claude = start("claude");
    assert!(
        claude["systemMessage"]
            .as_str()
            .unwrap()
            .ends_with(&format!("\n🪨 petit-poucet · {due}")),
        "{claude}"
    );
    let copilot = start("copilot");
    let context = copilot["additionalContext"].as_str().unwrap();
    assert!(
        context.contains("or looks wrong or outdated: fix it now (memory_save or memory_delete)"),
        "the clean-as-you-go rule: {context}"
    );
    assert!(
        context.contains(&format!(
            "Tell the user once, in one line: petit-poucet: {due}."
        )),
        "{copilot}"
    );

    // A cleanup read to its end records its time; nothing has changed since.
    let now = jiff::Timestamp::now();
    fs::write(vault.join(".last-cleanup"), format!("{now:.9}\n")).unwrap();
    let claude = start("claude");
    assert!(
        !claude["systemMessage"]
            .as_str()
            .unwrap()
            .contains("cleanup is due"),
        "{claude}"
    );
}

// A session that no longer loads all its notes proposes a cleanup, whatever the changed-notes threshold (#124).
#[test]
fn session_start_proposes_a_cleanup_once_its_notes_overflow_the_budget() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    copy_dir(Path::new(FIXTURE), &vault);
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    let config = home.path().join(".config/petit-poucet/config.toml");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(
        &config,
        text.replace(
            "session_start_max_bytes = 8000",
            "session_start_max_bytes = 2000",
        ),
    )
    .unwrap();
    let cleaned = jiff::Timestamp::now();
    fs::write(vault.join(".last-cleanup"), format!("{cleaned:.9}\n")).unwrap();
    let alpha_checkout = home.path().join("alpha");
    fs::create_dir(&alpha_checkout).unwrap();
    let event = serde_json::json!({"cwd": alpha_checkout}).to_string();
    let start = || -> String {
        let reply: serde_json::Value = serde_json::from_str(&hook(
            home.path(),
            &["session-start", "--agent", "claude"],
            &event,
        ))
        .unwrap();
        reply["systemMessage"].as_str().unwrap().to_string()
    };
    assert!(
        !start().contains("cleanup is due"),
        "nothing changed since the last cleanup"
    );

    let summary = "a preference long enough to fill the budget ".repeat(4);
    for i in 0..20 {
        fs::write(
            vault.join(format!("Preferences/filler-{i}.md")),
            format!("---\ntype: user\nscope: all repos\nsummary: {summary}{i}\n---\n\nx\n"),
        )
        .unwrap();
    }
    let shown = start();
    assert!(
        shown.ends_with("\n🪨 petit-poucet · a memory cleanup is due (this session's notes overflow its 2000-byte budget): ask to tidy your memory"),
        "{shown}"
    );
    assert_eq!(shown.matches("tidy").count(), 1, "one ask: {shown}");
    let copilot: serde_json::Value = serde_json::from_str(&hook(
        home.path(),
        &["session-start", "--agent", "copilot"],
        &event,
    ))
    .unwrap();
    let context = copilot["additionalContext"].as_str().unwrap();
    assert!(
        context.contains("Tell the user once, in one line: petit-poucet: a memory cleanup is due (this session's notes overflow its 2000-byte budget): ask to tidy your memory."),
        "an agent whose harness shows no hook line relays it: {context}"
    );

    // With a sync conflict too, the minimum budget keeps both lines the agent relays.
    fs::write(
        vault.join("Preferences/filler-0.sync-conflict-20261026-101112-ABCDEF7.md"),
        "older version\n",
    )
    .unwrap();
    let copilot: serde_json::Value = serde_json::from_str(&hook(
        home.path(),
        &["session-start", "--agent", "copilot"],
        &event,
    ))
    .unwrap();
    let context = copilot["additionalContext"].as_str().unwrap();
    assert!(context.len() <= 2000, "{} bytes", context.len());
    for relayed in [
        "Tell the user once, in one line: petit-poucet: 1 note has a sync conflict: ask your agent to merge it.",
        "Tell the user once, in one line: petit-poucet: a memory cleanup is due (this session's notes overflow its 2000-byte budget): ask to tidy your memory.",
    ] {
        assert!(context.contains(relayed), "{relayed}: {context}");
    }
}

#[test]
fn session_start_says_when_memory_is_unavailable() {
    let home = TempDir::new().unwrap();
    let broken = home.path().join("gone");
    let output = petit_poucet(home.path())
        .env("PETIT_POUCET_VAULT", &broken)
        .args(["hook", "session-start", "--agent", "copilot"])
        .output()
        .unwrap();
    let context: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let context = context["additionalContext"].as_str().unwrap();
    assert!(
        context.starts_with("Agent memory is UNAVAILABLE (vault not found"),
        "{context}"
    );
}

#[test]
fn session_start_without_a_vault_offers_to_create_one() {
    let home = TempDir::new().unwrap();
    let output = petit_poucet(home.path())
        .args(["hook", "session-start", "--agent", "claude"])
        .write_stdin("not json")
        .output()
        .unwrap();
    let context: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let context = context["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(context.contains("has no vault yet"), "{context}");
    let message: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        message["systemMessage"],
        "🪨 petit-poucet · no vault yet: the agent will offer to create one"
    );
    assert!(context.contains("`petit-poucet init`"), "{context}");
}

#[test]
fn stop_reminder_preserves_each_agents_reply_flow() {
    for agent in [
        "claude",
        "codex",
        "copilot",
        "cursor",
        "antigravity",
        "opencode",
        "omp",
    ] {
        let home = TempDir::new().unwrap();
        let event = r#"{"session_id":"reminder-flow","conversationId":"reminder-flow"}"#;
        let mut output = String::new();
        for _ in 0..3 {
            output = hook(home.path(), &["stop", "--agent", agent], event);
        }
        let reply: serde_json::Value = serde_json::from_str(&output).unwrap();
        let reason = reply["reason"]
            .as_str()
            .or_else(|| reply["followup_message"].as_str())
            .unwrap();
        assert!(!reason.contains("reply only"), "{agent}: {reason}");
        if agent == "opencode" {
            assert!(
                reason.contains("Answer the user's request first"),
                "{reason}"
            );
            assert!(
                reason.contains("without commenting on this memory check"),
                "{reason}"
            );
            assert!(!reason.contains("If nothing needs saving"), "{reason}");
        } else {
            // The harness needs a reply; a justification would bury the answer above it (#210).
            assert!(
                reason.contains("If nothing needs saving, say so in a few words: don't explain why or restate where things stand."),
                "{agent}: {reason}"
            );
        }
    }
}

// `claude -p` and Agent SDK clients (an ACP front end) have nobody to read the reminder; missing or unknown, it stays (#245).
// A resumed conversation goes on in the same transcript, its new lines marked by the run that resumed it.
#[test]
fn claude_reminds_only_in_sessions_a_person_started() {
    let home = TempDir::new().unwrap();
    let transcript_of = |name: &str, entrypoints: &[Option<&str>]| {
        let path = home.path().join(format!("{name}.jsonl"));
        let mut lines = String::from("{\"type\":\"summary\"}\n");
        for entrypoint in entrypoints {
            let entry = entrypoint.map_or(
                serde_json::json!({"type": "user"}),
                |e| serde_json::json!({"type": "user", "entrypoint": e}),
            );
            lines += &format!("{entry}\n");
        }
        std::fs::write(&path, lines).unwrap();
        path
    };
    let transcript = |name: &str, entrypoint: Option<&str>| transcript_of(name, &[entrypoint]);
    let reminded = |name: &str, transcript: Option<std::path::PathBuf>| {
        let event =
            serde_json::json!({"session_id": format!("{name}-245"), "transcript_path": transcript})
                .to_string();
        (0..3)
            .map(|_| hook(home.path(), &["stop", "--agent", "claude"], &event))
            .any(|reply| !reply.is_empty())
    };
    assert!(!reminded(
        "print",
        Some(transcript("print", Some("sdk-cli")))
    ));
    assert!(!reminded("sdk", Some(transcript("sdk", Some("sdk-ts")))));
    assert!(reminded(
        "terminal",
        Some(transcript("terminal", Some("cli")))
    ));
    assert!(reminded(
        "ide",
        Some(transcript("ide", Some("claude-vscode")))
    ));
    assert!(!reminded(
        "resumed-headless",
        Some(transcript_of(
            "resumed-headless",
            &[Some("cli"), Some("sdk-cli")]
        ))
    ));
    assert!(reminded(
        "resumed-terminal",
        Some(transcript_of(
            "resumed-terminal",
            &[Some("sdk-cli"), Some("cli")]
        ))
    ));
    // A later record that only mentions the word sets no mode.
    let titled = transcript("titled", Some("sdk-cli"));
    let mut lines = fs::read_to_string(&titled).unwrap();
    lines += "{\"type\":\"summary\",\"summary\":\"entrypoint\"}\n";
    fs::write(&titled, lines).unwrap();
    assert!(!reminded("titled", Some(titled)));
    assert!(reminded("unmarked", Some(transcript("unmarked", None))));
    assert!(reminded("missing", Some(home.path().join("missing.jsonl"))));
    assert!(reminded("none", None));
}

#[test]
fn stop_reminds_at_the_third_stop_then_every_tenth() {
    let home = TempDir::new().unwrap();
    let session = home
        .path()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let event = serde_json::json!({"sessionId": session}).to_string();
    let reminded: Vec<u32> = (1..=23)
        .filter(|_| !hook(home.path(), &["stop", "--agent", "copilot"], &event).is_empty())
        .collect();
    assert_eq!(reminded, [3, 13, 23]);

    let active = serde_json::json!({"session_id": session, "stop_hook_active": true}).to_string();
    assert_eq!(
        hook(home.path(), &["stop", "--agent", "claude"], &active),
        ""
    );
}

#[test]
fn stop_never_reminds_without_a_session_id_and_keeps_counters_in_their_folder() {
    let home = TempDir::new().unwrap();
    for event in ["{}", r#"{"session_id": "../"}"#, "not json"] {
        let stops: Vec<String> = (1..=5)
            .map(|_| hook(home.path(), &["stop", "--agent", "claude"], event))
            .collect();
        assert!(stops.iter().all(String::is_empty), "{event}");
    }
    let event = serde_json::json!({"session_id": "../escape"}).to_string();
    hook(home.path(), &["stop", "--agent", "claude"], &event);
    assert_eq!(
        fs::read_to_string(home.path().join(".cache/petit-poucet/stops/escape")).unwrap(),
        "1"
    );
    assert!(!home.path().parent().unwrap().join("escape").exists());
}

#[test]
fn stop_counters_of_two_users_sharing_a_temp_folder_stay_apart() {
    let temp = TempDir::new().unwrap();
    let (alice, bob) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let stop = |home: &Path| {
        let event = r#"{"session_id": "same-id"}"#;
        stdout(&hook_output(
            home,
            temp.path(),
            &["stop", "--agent", "claude"],
            event,
        ))
    };
    let _ = (stop(alice.path()), stop(alice.path()));
    assert_eq!(
        stop(bob.path()),
        "",
        "bob's first stop is not alice's third"
    );
    assert!(stop(alice.path()).contains("block"));
}

#[cfg(unix)]
#[test]
fn an_unwritable_stops_folder_in_the_shared_temp_folder_does_not_silence_the_reminder() {
    use std::os::unix::fs::PermissionsExt;
    let (home, temp) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let foreign = temp.path().join("petit-poucet-stops");
    fs::create_dir(&foreign).unwrap();
    fs::set_permissions(&foreign, fs::Permissions::from_mode(0o555)).unwrap();
    let event = r#"{"session_id": "s1"}"#;
    let replies: Vec<String> = (0..3)
        .map(|_| {
            stdout(&hook_output(
                home.path(),
                temp.path(),
                &["stop", "--agent", "claude"],
                event,
            ))
        })
        .collect();
    assert_eq!(replies[..2], ["", ""]);
    assert!(replies[2].contains("block"), "{replies:?}");
}

#[cfg(unix)]
#[test]
fn stop_says_in_one_line_why_it_cannot_count_and_lets_the_session_go_on() {
    use std::os::unix::fs::PermissionsExt;
    let home = TempDir::new().unwrap();
    let stops = home.path().join(".cache/petit-poucet/stops");
    fs::create_dir_all(&stops).unwrap();
    fs::set_permissions(&stops, fs::Permissions::from_mode(0o555)).unwrap();
    let event = r#"{"session_id": "s1"}"#;
    for _ in 0..3 {
        let output = hook_output(
            home.path(),
            home.path(),
            &["stop", "--agent", "claude"],
            event,
        );
        assert_eq!(stdout(&output), "");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
        assert!(
            stderr.starts_with("petit-poucet: stop not counted: ") && stderr.contains("stops"),
            "{stderr}"
        );
    }
}

#[test]
fn stop_reminder_shows_a_line_to_claude_code_users_only() {
    let home = TempDir::new().unwrap();
    for agent in ["claude", "copilot"] {
        let session = format!(
            "{}-{agent}",
            home.path().file_name().unwrap().to_str().unwrap()
        );
        let event = serde_json::json!({"session_id": session}).to_string();
        let stop = || hook(home.path(), &["stop", "--agent", agent], &event);
        let _ = (stop(), stop());
        let third = stop();
        let reminder: serde_json::Value = serde_json::from_str(&third).unwrap();
        assert_eq!(reminder["decision"], "block");
        let expected = (agent == "claude")
            .then_some("🪨 petit-poucet · checking whether this session is worth remembering");
        assert_eq!(reminder["systemMessage"].as_str(), expected, "{agent}");
    }
}

#[test]
fn init_without_a_path_uses_agent_memory_in_home_and_says_how_to_change_it() {
    let home = TempDir::new().unwrap();
    let output = petit_poucet(home.path()).arg("init").output().unwrap();
    assert!(output.status.success());
    let vault = dunce::canonicalize(home.path())
        .unwrap()
        .join("agent-memory");
    assert!(vault.join("Index.md").is_file());
    let config = home.path().join(".config/petit-poucet/config.toml");
    assert_eq!(
        stdout(&output),
        format!(
            "vault created at {} (0 notes)\nto use another folder, change `vault` in {}\n",
            vault.display(),
            config.display()
        )
    );
}

fn setup(home: &Path, args: &[&str]) -> (bool, String) {
    let output = petit_poucet(home).arg("setup").args(args).output().unwrap();
    (output.status.success(), stdout(&output))
}

// A PATH folder holding the host's git alone, for a test about a program missing from PATH.
fn only_git_on_path() -> TempDir {
    let git = format!("git{}", std::env::consts::EXE_SUFFIX);
    let host_git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join(&git))
        .find(|path| path.is_file())
        .unwrap();
    let bin = TempDir::new().unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&host_git, bin.path().join(&git)).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(&host_git, bin.path().join(&git)).unwrap();
    bin
}

fn write(home: &Path, path: &str, text: &str) {
    let path = home.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn setup_says_it_found_a_vault_already_in_place() {
    let home = TempDir::new().unwrap();
    write(
        home.path(),
        "agent-memory/Preferences/rule.md",
        "---\ntype: feedback\nscope: all repos\nsummary: s\ncreated: 2026-10-27\ntags: [agent-memory]\n---\n\n# Rule\n",
    );
    let (ok, out) = setup(home.path(), &[]);
    assert!(ok, "{out}");
    let vault = dunce::canonicalize(home.path().join("agent-memory")).unwrap();
    assert!(
        out.starts_with(&format!("vault: found at {} (1 notes)", vault.display())),
        "{out}"
    );
}

#[test]
fn setup_creates_the_vault_once_and_reports_each_agent() {
    let home = TempDir::new().unwrap();
    let (ok, out) = setup(home.path(), &[]);
    assert!(ok, "{out}");
    let vault = dunce::canonicalize(home.path().join("agent-memory")).unwrap();
    assert!(
        out.starts_with(&format!("vault: created at {} (0 notes)", vault.display())),
        "{out}"
    );
    assert!(
        out.ends_with(
            "agents: none found (supported: Claude Code, GitHub Copilot, Codex, Cursor, Antigravity CLI, OpenCode, omp, Hermes Agent)\n"
        ),
        "{out}"
    );
    assert!(vault.join("Index.md").is_file());

    fs::create_dir(home.path().join(".claude")).unwrap();
    fs::create_dir(home.path().join(".copilot")).unwrap();
    let (ok, again) = setup(home.path(), &[]);
    assert!(ok, "{again}");
    let skills = |dir: &str| home.path().join(dir).display().to_string();
    assert_eq!(
        again,
        format!(
            "vault: {} (0 notes)\n\
             Claude Code: set up (MCP server in ~/.claude.json, hooks in settings.json): restart Claude Code\n\
             Claude Code skills: installed in {} (with the memory-cleanup subagent)\n\
             GitHub Copilot: set up (MCP server in mcp-config.json, hooks in hooks/petit-poucet.json)\n\
             GitHub Copilot skills: installed in {} (with the memory-cleanup subagent)\n",
            vault.display(),
            skills(".claude/skills"),
            skills(".agents/skills"),
        )
    );
    assert_eq!(
        git_log(&vault),
        "init: vault\n",
        "the vault is created once"
    );
}

// A vault made before 0.7 gets the Syncthing lines from `setup`, which `update` runs (#81).
#[test]
fn setup_adds_the_sync_lines_to_an_older_vault_once() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    fs::remove_file(vault.join(".stignore")).unwrap();
    let gitignore = vault.join(".gitignore");
    let older = fs::read_to_string(&gitignore)
        .unwrap()
        .replace("*.sync-conflict-*\n", "");
    fs::write(&gitignore, &older).unwrap();
    let git = |args: &[&str]| common::git_command(&vault).args(args).output().unwrap();
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "--quiet",
        "-am",
        "older",
    ]);

    for _ in 0..2 {
        let (ok, out) = setup(home.path(), &[]);
        assert!(ok, "{out}");
    }
    assert_eq!(
        fs::read_to_string(&gitignore).unwrap(),
        format!("{older}*.sync-conflict-*\n")
    );
    assert!(
        fs::read_to_string(vault.join(".stignore"))
            .unwrap()
            .contains("/.git\n")
    );
    assert_eq!(git_log(&vault), "setup: ignore files\nolder\ninit: vault\n");
    assert!(git(&["status", "--porcelain"]).stdout.is_empty());
}

// Without Syncthing, `sync` says how to install and start it on this OS, after writing the vault's ignore files (#134).
#[test]
fn sync_without_syncthing_says_how_to_install_it() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    // A user's line above petit-poucet's, so putting theirs first is a change to commit.
    let stignore = vault.join(".stignore");
    let text = fs::read_to_string(&stignore).unwrap();
    fs::write(&stignore, format!("!/Index.md\n{text}")).unwrap();
    // Only git on PATH: Syncthing may be installed next to the host's git (#175).
    let bin = only_git_on_path();

    // A fresh machine often has no git identity yet: the files are written all the same (#140).
    let output = without_git_identity(home.path())
        .env("PATH", bin.path())
        .arg("sync")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let out = stdout(&output);
    assert!(out.starts_with("not committed: "), "{out}");
    assert!(
        out.contains("\nSyncthing is not installed. Install it, start it at login, then run `petit-poucet sync` again:\n  "),
        "{out}"
    );
    let written = fs::read_to_string(&stignore).unwrap();
    assert!(
        written.starts_with("/.git\n") && written.ends_with("\n!/Index.md\n"),
        "written before anything is shared, petit-poucet's lines first: {written}"
    );
}

// A config written by an older version gets the settings added since, the user's own lines kept, as soon as it is read.
#[test]
fn an_older_config_gets_the_new_settings_written_in() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    let old = format!(
        "# mine\nvault = {}\ngit_autocommit = false\n",
        toml::Value::from(vault.display().to_string())
    );
    write(home.path(), ".config/petit-poucet/config.toml", &old);

    let (ok, out) = setup(home.path(), &["--check"]);
    assert!(ok && out.starts_with("vault: "), "{out}");
    let config = home.path().join(".config/petit-poucet/config.toml");
    assert_eq!(
        fs::read_to_string(&config).unwrap(),
        format!(
            "{old}full_review_max_notes = 300\nreview_max_pages = 10\nactive_days = 30\nunused_days = 90\nsummary_max_chars = 200\nsession_start_max_bytes = 8000\ncleanup_reminder_notes = 30\ncleanup_reminder_days = 30\n"
        )
    );
}

#[test]
fn setup_check_warns_when_a_session_would_leave_notes_out() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    write(
        home.path(),
        "vault/Preferences/rule.md",
        "---\ntype: feedback\nscope: all repos\nsummary: s\ncreated: 2026-10-27\ntags: [agent-memory]\n---\n\n# Rule\n",
    );
    for i in 0..30 {
        write(
            home.path(),
            &format!("vault/Preferences/rule-{i}.md"),
            "---\ntype: feedback\nscope: all repos\nsummary: another rule the user stated\ncreated: 2026-10-27\ntags: [agent-memory]\n---\n\n# Rule\n",
        );
    }
    let config = |extra: &str| {
        let vault = toml::Value::from(vault.display().to_string());
        write(
            home.path(),
            ".config/petit-poucet/config.toml",
            &format!("vault = {vault}\n{extra}"),
        );
    };
    config("");
    let (_, out) = setup(home.path(), &["--check"]);
    assert!(!out.contains("warning"), "{out}");

    config("session_start_max_bytes = 2000\n");
    let (_, out) = setup(home.path(), &["--check"]);
    assert!(out.contains("vault: warning: Preferences: "), "{out}");
}

#[test]
fn setup_check_fails_until_every_agent_found_is_set_up() {
    let home = TempDir::new().unwrap();
    let (ok, out) = setup(home.path(), &["--check"]);
    assert!(!ok);
    assert!(
        out.starts_with("vault: none yet: run `petit-poucet setup`\n"),
        "{out}"
    );
    assert!(
        !home.path().join("agent-memory").exists(),
        "check changes nothing"
    );

    setup(home.path(), &[]);
    fs::create_dir(home.path().join(".copilot")).unwrap();
    let (ok, out) = setup(home.path(), &["--check"]);
    assert!(
        !ok && out.contains("GitHub Copilot: missing the MCP server"),
        "{out}"
    );
    setup(home.path(), &[]);
    let (ok, out) = setup(home.path(), &["--check"]);
    assert!(ok, "{out}");
    assert!(out.ends_with("GitHub Copilot skills: installed\n"), "{out}");
}

// Hermes's own template documents options as long runs of commented-out lines; setup and setup --check
// must read such a config, not fail it (#280).
#[test]
fn setup_check_reads_a_hermes_config_with_a_long_run_of_comments() {
    let home = TempDir::new().unwrap();
    setup(home.path(), &[]);
    let exe = env!("CARGO_BIN_EXE_petit-poucet");
    let command = if cfg!(windows) {
        format!("\"{exe}\" hook session-start --agent hermes")
    } else {
        shlex::try_join([exe, "hook", "session-start", "--agent", "hermes"]).unwrap()
    };
    let command = serde_json::to_string(&command).unwrap();
    let server = serde_json::to_string(exe).unwrap();
    let comments = "  # a documented option Hermes ships commented out\n".repeat(1_500);
    let config = if cfg!(windows) {
        "AppData/Local/hermes/config.yaml"
    } else {
        ".hermes/config.yaml"
    };
    write(
        home.path(),
        config,
        &format!(
            "hooks:\n{comments}  pre_llm_call:\n    - command: /usr/bin/theirs\n    - command: {command}\n      timeout: 30\n  output_spill:\n    max_chars: 8000\nmcp_servers:\n  petit-poucet:\n    command: {server}\n    args: [serve]\n"
        ),
    );
    let (_, out) = setup(home.path(), &["--check"]);
    assert!(out.contains("Hermes Agent: set up\n"), "{out}");
}

#[test]
fn setup_for_one_agent_and_uninstall_keep_the_vault() {
    let home = TempDir::new().unwrap();
    setup(home.path(), &[]);
    let (_, one) = setup(home.path(), &["--agent", "claude"]);
    assert!(
        one.ends_with("Claude Code: not found on this machine\n"),
        "{one}"
    );

    fs::create_dir(home.path().join(".claude")).unwrap();
    assert!(setup(home.path(), &["--agent", "claude"]).0);
    let (ok, out) = setup(home.path(), &["--uninstall"]);
    let vault = dunce::canonicalize(home.path().join("agent-memory")).unwrap();
    assert!(ok);
    assert_eq!(
        out,
        format!(
            "vault: kept at {}\nClaude Code: removed (MCP server and hooks)\nClaude Code skills: removed\n",
            vault.display()
        )
    );
    assert!(vault.join("Index.md").is_file());

    let conflict = petit_poucet(home.path())
        .args(["setup", "--check", "--uninstall"])
        .output()
        .unwrap();
    assert!(!conflict.status.success());
}

// An agent's config can hold secrets: setup, uninstall and the backups keep it as private as it was (#169).
#[cfg(unix)]
#[test]
fn setup_and_uninstall_keep_a_private_agent_config_private() {
    use std::os::unix::fs::PermissionsExt;
    let home = TempDir::new().unwrap();
    let config = home.path().join(".claude.json");
    let backup = home.path().join(".claude.json.petit-poucet.bak");
    let mine = "{\n  \"mcpServers\": {\n    \"other\": {\n      \"command\": \"other\",\n      \"env\": {\n        \"TOKEN\": \"synthetic\"\n      }\n    }\n  }\n}\n";
    fs::create_dir(home.path().join(".claude")).unwrap();
    fs::write(&config, mine).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    // A backup an older version left readable.
    fs::write(&backup, "old").unwrap();
    fs::set_permissions(&backup, fs::Permissions::from_mode(0o644)).unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;

    for args in [
        &["--agent", "claude"][..],
        &["--agent", "claude"],
        &["--uninstall"],
    ] {
        let (ok, out) = setup(home.path(), args);
        assert!(ok, "{out}");
        assert_eq!(mode(&config), 0o600, "{args:?}");
        assert_eq!(mode(&backup), 0o600, "{args:?}");
    }
    assert_eq!(fs::read_to_string(&config).unwrap(), mine);
    let replaced = fs::read_to_string(&backup).unwrap();
    assert!(
        replaced.contains("\"TOKEN\": \"synthetic\"") && replaced.contains("petit-poucet"),
        "the backup holds what uninstall replaced: {replaced}"
    );
}

#[test]
fn setup_wires_codex_in_and_out() {
    let home = TempDir::new().unwrap();
    let codex = home.path().join(".codex");
    write(home.path(), ".codex/config.toml", "model = \"gpt-6\"\n");
    let exe = dunce::canonicalize(Path::new(env!("CARGO_BIN_EXE_petit-poucet"))).unwrap();

    let (ok, out) = setup(home.path(), &[]);
    assert!(ok, "{out}");
    assert!(
        out.contains("Codex: set up (MCP server in config.toml, hooks in hooks.json): open Codex and trust its hooks once with /hooks\n"),
        "{out}"
    );
    let skills = home.path().join(".agents/skills");
    assert!(
        out.ends_with(&format!(
            "Codex skills: installed in {} (with the memory-cleanup subagent)\n",
            skills.display()
        )),
        "{out}"
    );
    assert!(skills.join("tidy-memory/SKILL.md").is_file());
    assert!(codex.join("agents/memory-cleanup.toml").is_file());
    let config = fs::read_to_string(codex.join("config.toml")).unwrap();
    assert!(config.starts_with("model = \"gpt-6\"\n"), "{config}");
    let parsed: toml::Table = toml::from_str(&config).unwrap();
    assert_eq!(
        parsed["mcp_servers"]["petit-poucet"]["command"].as_str(),
        exe.to_str()
    );
    let hooks: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(codex.join("hooks.json")).unwrap()).unwrap();
    let start = hooks["hooks"]["SessionStart"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    // The command line names this binary, whatever quoting the OS's shell needs.
    let (path, args) = start.split_once(" hook ").unwrap();
    assert_eq!(args, "session-start --agent codex");
    #[cfg(unix)]
    assert_eq!(shlex::split(path).unwrap(), [exe.display().to_string()]);
    #[cfg(windows)]
    assert!(Path::new(path).is_file(), "{path}");

    assert!(setup(home.path(), &["--check"]).0);
    assert!(
        setup(home.path(), &[])
            .1
            .contains("Codex: already set up\n")
    );
    let (ok, out) = setup(home.path(), &["--uninstall"]);
    assert!(
        ok && out.contains("Codex: removed (MCP server and hooks)\n"),
        "{out}"
    );
    assert!(out.ends_with("Codex skills: removed\n"), "{out}");
    assert!(!skills.join("tidy-memory").exists());
    assert_eq!(
        fs::read_to_string(codex.join("config.toml")).unwrap(),
        "model = \"gpt-6\"\n"
    );
    let (ok, out) = setup(home.path(), &["--check"]);
    assert!(
        !ok && out.contains("Codex: missing the MCP server"),
        "{out}"
    );
}

#[test]
fn setup_uninstall_keeps_the_users_files_in_a_shared_skill_folder() {
    let home = TempDir::new().unwrap();
    fs::create_dir(home.path().join(".codex")).unwrap();
    fs::create_dir(home.path().join(".cursor")).unwrap();
    assert!(setup(home.path(), &[]).0);
    let skills = home.path().join(".agents/skills");
    write(home.path(), ".agents/skills/memory/notes.md", "the user's");

    let (ok, out) = setup(home.path(), &["--uninstall", "--agent", "codex"]);
    assert!(ok && out.ends_with("skills kept for Cursor\n"), "{out}");
    assert!(skills.join("memory/SKILL.md").is_file());

    let (ok, out) = setup(home.path(), &["--uninstall", "--agent", "cursor"]);
    assert!(ok && out.ends_with("Cursor skills: removed\n"), "{out}");
    assert!(!skills.join("memory/SKILL.md").exists());
    assert_eq!(
        fs::read_to_string(skills.join("memory/notes.md")).unwrap(),
        "the user's"
    );
    assert!(!skills.join("migrate-memory").exists());
    assert!(!skills.join("tidy-memory").exists());

    let (ok, out) = setup(home.path(), &["--uninstall", "--agent", "cursor"]);
    assert!(
        ok && out.ends_with("Cursor skills: nothing to remove\n"),
        "{out}"
    );
    assert!(skills.join("memory/notes.md").is_file());
}

#[test]
fn setup_uninstall_preserves_foreign_hooks() {
    use serde_json::{Value, json};

    let home = TempDir::new().unwrap();
    fs::create_dir(home.path().join(".claude")).unwrap();
    fs::create_dir(home.path().join(".codex")).unwrap();
    assert!(setup(home.path(), &[]).0);

    let foreign = json!({"type": "command", "command": "notify"});
    let hookless = json!({"matcher": "Bash"});
    let null_hooks = json!({"matcher": "Edit", "hooks": null});
    let scalar_hooks = json!({"matcher": "Read", "hooks": "keep"});
    let only_foreign = json!({"matcher": "Write", "hooks": [foreign]});
    let scalar_group = json!("not a group");
    let array_group = json!(["not", "a", "group"]);
    let mixed_foreign = json!({"matcher": "*", "timeout": 5, "hooks": [foreign]});
    let files = [".claude/settings.json", ".codex/hooks.json"];
    for file in files {
        let path = home.path().join(file);
        let mut settings: Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let ours = settings["hooks"]["Stop"][0]["hooks"][0].clone();
        let mut mixed = mixed_foreign.clone();
        mixed["hooks"].as_array_mut().unwrap().push(ours);
        settings["hooks"]["Stop"].as_array_mut().unwrap().extend([
            mixed,
            hookless.clone(),
            null_hooks.clone(),
            scalar_hooks.clone(),
            only_foreign.clone(),
            scalar_group.clone(),
            array_group.clone(),
        ]);
        settings["hooks"]["Notification"] = json!("scalar event");
        settings["model"] = json!("keep");
        fs::write(&path, serde_json::to_string_pretty(&settings).unwrap()).unwrap();
    }

    let (ok, out) = setup(home.path(), &[]);
    assert!(ok, "{out}");
    for file in files {
        let text = fs::read_to_string(home.path().join(file)).unwrap();
        let settings: Value = serde_json::from_str(&text).unwrap();
        let stop = settings["hooks"]["Stop"].as_array().unwrap();
        let ours = |group: &&Value| group.to_string().contains("petit-poucet");
        assert_eq!(stop.iter().filter(ours).count(), 1, "{file}: {text}");
        assert!(stop.contains(&mixed_foreign), "{file}: {text}");
        for kept in [
            &hookless,
            &null_hooks,
            &scalar_hooks,
            &only_foreign,
            &scalar_group,
            &array_group,
        ] {
            assert!(stop.contains(kept), "{file}: {kept}");
        }
        assert_eq!(settings["hooks"]["Notification"], "scalar event", "{file}");
        assert_eq!(settings["model"], "keep", "{file}");
    }

    let (ok, out) = setup(home.path(), &["--uninstall"]);
    assert!(ok, "{out}");
    let expected = json!({
        "hooks": {
            "Stop": [
                mixed_foreign, hookless, null_hooks, scalar_hooks, only_foreign,
                scalar_group, array_group
            ],
            "Notification": "scalar event"
        },
        "model": "keep"
    });
    for file in files {
        let text = fs::read_to_string(home.path().join(file)).unwrap();
        assert!(!text.contains("petit-poucet"), "{file}: {text}");
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            expected,
            "{file}"
        );
    }

    let after_first: Vec<String> = files
        .iter()
        .map(|file| fs::read_to_string(home.path().join(file)).unwrap())
        .collect();
    let (ok, out) = setup(home.path(), &["--uninstall"]);
    assert!(ok, "{out}");
    for (file, before) in files.iter().zip(&after_first) {
        let text = fs::read_to_string(home.path().join(file)).unwrap();
        assert_eq!(&text, before, "{file}");
    }
}

#[test]
fn codex_hooks_reply_in_codex_format() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    copy_dir(Path::new(FIXTURE), &vault);
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    let event =
        serde_json::json!({"cwd": home.path(), "session_id": "codex-1", "source": "startup"});
    let start: serde_json::Value = serde_json::from_str(&hook(
        home.path(),
        &["session-start", "--agent", "codex"],
        &event.to_string(),
    ))
    .unwrap();
    assert_eq!(start["hookSpecificOutput"]["hookEventName"], "SessionStart");
    assert!(
        start["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .starts_with("Agent memory (petit-poucet)")
    );
    assert!(
        start["systemMessage"]
            .as_str()
            .unwrap()
            .starts_with("🪨 petit-poucet ·")
    );
    // A resumed Codex session still holds the memory it loaded: loading it again would repeat it.
    let resume =
        serde_json::json!({"cwd": home.path(), "session_id": "codex-1", "source": "resume"});
    assert_eq!(
        hook(
            home.path(),
            &["session-start", "--agent", "codex"],
            &resume.to_string()
        ),
        ""
    );

    let stop = serde_json::json!({"session_id": "codex-1", "stop_hook_active": false}).to_string();
    let replies: Vec<String> = (0..3)
        .map(|_| hook(home.path(), &["stop", "--agent", "codex"], &stop))
        .collect();
    let third: serde_json::Value = serde_json::from_str(&replies[2]).unwrap();
    assert_eq!(third["decision"], "block");
    assert!(
        third["reason"]
            .as_str()
            .unwrap()
            .starts_with("Memory check")
    );
}

// A fresh machine or a container often has no git identity, and git must not guess one.
fn without_git_identity(home: &Path) -> assert_cmd::Command {
    let config = home.join("gitconfig-no-identity");
    fs::write(&config, "[user]\n\tuseConfigOnly = true\n").unwrap();
    let mut cmd = petit_poucet(home);
    for var in [
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_COMMITTER_NAME",
        "GIT_COMMITTER_EMAIL",
    ] {
        cmd.env_remove(var);
    }
    cmd.env("GIT_CONFIG_GLOBAL", config);
    cmd
}

#[test]
fn init_and_setup_work_without_a_git_identity() {
    let home = TempDir::new().unwrap();
    let output = without_git_identity(home.path())
        .arg("setup")
        .output()
        .unwrap();
    let (out, err) = (stdout(&output), String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "{out}{err}");
    assert!(out.contains("\nvault: not committed: "), "{out}");
    assert!(out.contains("vault: set your git identity"), "{out}");
    assert!(
        out.ends_with(
            "agents: none found (supported: Claude Code, GitHub Copilot, Codex, Cursor, Antigravity CLI, OpenCode, omp, Hermes Agent)\n"
        ),
        "{out}"
    );
    assert!(home.path().join("agent-memory/Index.md").is_file());

    // Again on the existing vault, which now lacks a line `setup` adds (#140).
    fs::remove_file(home.path().join("agent-memory/.stignore")).unwrap();
    let output = without_git_identity(home.path())
        .arg("setup")
        .output()
        .unwrap();
    let out = stdout(&output);
    assert!(output.status.success(), "{out}");
    assert!(
        out.starts_with(&format!(
            "vault: {} (0 notes)\nvault: not committed: ",
            dunce::canonicalize(home.path().join("agent-memory"))
                .unwrap()
                .display()
        )),
        "{out}"
    );
    assert!(out.contains("vault: set your git identity"), "{out}");
    assert!(home.path().join("agent-memory/.stignore").is_file());

    // A home of its own: no config left by the setup above.
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    let output = without_git_identity(home.path())
        .args(["init", vault.to_str().unwrap()])
        .output()
        .unwrap();
    let (out, err) = (stdout(&output), String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "{out}{err}");
    assert!(out.contains("\nnot committed: "), "{out}");
    assert!(vault.join("Index.md").is_file());
}

// petit-poucet 0.2 came as a plugin; Copilot CLI 1.0.90 installs one from a local folder without copying it (#54).
fn with_old_copilot_plugin(home: &Path) {
    setup(home, &[]);
    write(
        home,
        ".copilot/settings.json",
        r#"{"enabledPlugins": {"petit-poucet@petit-poucet": true}}"#,
    );
}

#[test]
fn setup_leaves_the_agent_alone_while_its_old_plugin_stays() {
    let home = TempDir::new().unwrap();
    with_old_copilot_plugin(home.path());
    let (ok, out) = setup(home.path(), &["--check"]);
    assert!(!ok);
    assert!(
        out.ends_with("GitHub Copilot: its old petit-poucet plugin is still installed: run `petit-poucet setup --agent copilot`\n"),
        "{out}"
    );

    // No `copilot` to remove it with: the plugin's hooks would run next to new ones, so nothing is written.
    let empty = TempDir::new().unwrap();
    let output = petit_poucet(home.path())
        .env("PATH", empty.path())
        .args(["setup", "--agent", "copilot"])
        .output()
        .unwrap();
    let out = stdout(&output);
    assert!(
        out.contains("GitHub Copilot: couldn't remove its old petit-poucet plugin (")
            && out.ends_with(
                "run `copilot plugin uninstall petit-poucet`, then `petit-poucet setup` again\n"
            ),
        "{out}"
    );
    assert!(!home.path().join(".copilot/mcp-config.json").exists());
}

#[cfg(unix)]
#[test]
fn setup_removes_the_old_plugin_then_wires_the_agent() {
    let home = TempDir::new().unwrap();
    with_old_copilot_plugin(home.path());
    let bin = TempDir::new().unwrap();
    let copilot = bin.path().join("copilot");
    fs::write(
        &copilot,
        format!(
            "#!/bin/sh\necho \"$*\" > '{}'\n",
            bin.path().join("args").display()
        ),
    )
    .unwrap();
    fs::set_permissions(
        &copilot,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();

    let output = petit_poucet(home.path())
        .env("PATH", bin.path())
        .args(["setup", "--agent", "copilot"])
        .output()
        .unwrap();
    let out = stdout(&output);
    assert!(output.status.success(), "{out}");
    assert!(
        out.contains("GitHub Copilot: removed its old petit-poucet plugin\nGitHub Copilot: set up"),
        "{out}"
    );
    assert_eq!(
        fs::read_to_string(bin.path().join("args")).unwrap(),
        "plugin uninstall petit-poucet\n"
    );
    assert!(
        home.path()
            .join(".copilot/hooks/petit-poucet.json")
            .is_file()
    );
}

#[test]
fn setup_wires_cursor_in_and_out() {
    let home = TempDir::new().unwrap();
    let cursor = home.path().join(".cursor");
    write(
        home.path(),
        ".cursor/mcp.json",
        r#"{"mcpServers": {"other": {"url": "http://localhost:1"}}}"#,
    );
    let exe = dunce::canonicalize(Path::new(env!("CARGO_BIN_EXE_petit-poucet"))).unwrap();

    let (ok, out) = setup(home.path(), &[]);
    assert!(ok, "{out}");
    assert!(
        out.contains(
            "Cursor: set up (MCP server in mcp.json, hooks in hooks.json): restart Cursor\n"
        ),
        "{out}"
    );
    let mcp: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(cursor.join("mcp.json")).unwrap()).unwrap();
    assert_eq!(mcp["mcpServers"]["other"]["url"], "http://localhost:1");
    assert_eq!(
        mcp["mcpServers"]["petit-poucet"]["command"],
        exe.display().to_string()
    );

    assert!(
        home.path()
            .join(".cursor/agents/memory-cleanup.md")
            .is_file()
    );
    assert!(setup(home.path(), &["--check"]).0);
    let (ok, out) = setup(home.path(), &["--uninstall"]);
    assert!(
        ok && out.contains("Cursor: removed (MCP server and hooks)\n"),
        "{out}"
    );
    assert!(out.ends_with("Cursor skills: removed\n"), "{out}");
    let (ok, out) = setup(home.path(), &["--check"]);
    assert!(
        !ok && out.contains("Cursor: missing the MCP server"),
        "{out}"
    );
}

#[test]
fn cursor_hooks_reply_in_cursor_format() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    copy_dir(Path::new(FIXTURE), &vault);
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    // Cursor gives the project folder only as workspace_roots: the fixture's `alpha` is matched by folder name.
    let alpha = home.path().join("alpha");
    fs::create_dir(&alpha).unwrap();
    let event = serde_json::json!({"conversation_id": "c-1", "workspace_roots": [alpha]});
    let start: serde_json::Value = serde_json::from_str(&hook(
        home.path(),
        &["session-start", "--agent", "cursor"],
        &event.to_string(),
    ))
    .unwrap();
    let context = start["additional_context"].as_str().unwrap();
    assert!(context.contains("[[plugin-design]]"), "{context}");
    assert_eq!(start.as_object().unwrap().len(), 1, "{start}");

    let stop = |loop_count: u32| {
        let event = serde_json::json!({"conversation_id": "c-1", "status": "completed", "loop_count": loop_count});
        hook(
            home.path(),
            &["stop", "--agent", "cursor"],
            &event.to_string(),
        )
    };
    let replies: Vec<String> = (0..3).map(|_| stop(0)).collect();
    assert_eq!(&replies[..2], ["", ""]);
    let third: serde_json::Value = serde_json::from_str(&replies[2]).unwrap();
    assert!(
        third["followup_message"]
            .as_str()
            .unwrap()
            .starts_with("Memory check")
    );
    assert_eq!(stop(1), "", "never reminds again inside its own follow-up");
}

#[test]
fn setup_wires_antigravity_in_and_out() {
    let home = TempDir::new().unwrap();
    let config = home.path().join(".gemini/config");
    let mine = r#"{"mcpServers": {"other": {"serverUrl": "http://localhost:1"}}}"#;
    write(home.path(), ".gemini/config/mcp_config.json", mine);
    let exe = dunce::canonicalize(Path::new(env!("CARGO_BIN_EXE_petit-poucet"))).unwrap();

    let (ok, out) = setup(home.path(), &[]);
    assert!(ok, "{out}");
    assert!(
        out.contains(
            "Antigravity CLI: set up (MCP server in mcp_config.json, hooks in hooks.json)\n"
        ),
        "{out}"
    );
    let read = |file: &str| -> serde_json::Value {
        serde_json::from_str(&fs::read_to_string(config.join(file)).unwrap()).unwrap()
    };
    let mcp = read("mcp_config.json");
    assert_eq!(
        mcp["mcpServers"]["other"]["serverUrl"],
        "http://localhost:1"
    );
    assert_eq!(
        mcp["mcpServers"]["petit-poucet"]["command"],
        exe.display().to_string()
    );
    assert!(read("hooks.json")["petit-poucet"]["SessionStart"].is_array());
    assert!(
        out.ends_with(&format!(
            "Antigravity CLI skills: installed in {} (with the memory-cleanup subagent)\n",
            config.join("skills").display()
        )),
        "{out}"
    );
    assert!(config.join("agents/memory-cleanup/agent.md").is_file());

    assert!(setup(home.path(), &["--check"]).0);
    let (ok, out) = setup(home.path(), &["--uninstall"]);
    assert!(
        ok && out.contains("Antigravity CLI: removed (MCP server and hooks)\n"),
        "{out}"
    );
    assert_eq!(
        read("mcp_config.json"),
        serde_json::from_str::<serde_json::Value>(mine).unwrap()
    );
}

#[test]
fn setup_wires_opencode_in_and_out() {
    let home = TempDir::new().unwrap();
    let config = home.path().join(".config/opencode");
    let mine = r#"{"model": "anthropic/claude", "mcp": {"servers": {"other": {"type": "remote", "url": "http://localhost:1"}}}}"#;
    write(home.path(), ".config/opencode/opencode.json", mine);
    let exe = dunce::canonicalize(Path::new(env!("CARGO_BIN_EXE_petit-poucet"))).unwrap();

    let (ok, out) = setup(home.path(), &[]);
    assert!(ok, "{out}");
    assert!(
        out.contains("OpenCode: set up (MCP server in opencode.json, plugin in plugins/petit-poucet.js): restart OpenCode\n"),
        "{out}"
    );
    let read = || -> serde_json::Value {
        serde_json::from_str(&fs::read_to_string(config.join("opencode.json")).unwrap()).unwrap()
    };
    assert_eq!(
        read()["mcp"]["servers"]["other"]["url"],
        "http://localhost:1"
    );
    assert_eq!(
        read()["mcp"]["servers"]["petit-poucet"],
        serde_json::json!({"type": "local", "command": [exe.display().to_string(), "serve"]})
    );
    let plugin = fs::read_to_string(config.join("plugins/petit-poucet.js")).unwrap();
    assert!(
        plugin.contains(&format!(
            "const EXE = {};",
            serde_json::to_string(&exe.display().to_string()).unwrap()
        )),
        "{plugin}"
    );
    assert!(
        out.ends_with(&format!(
            "OpenCode skills: installed in {} (with the memory-cleanup subagent)\n",
            home.path().join(".agents/skills").display()
        )),
        "{out}"
    );
    assert!(config.join("agents/memory-cleanup.md").is_file());

    assert!(setup(home.path(), &["--check"]).0);
    let (ok, out) = setup(home.path(), &["--uninstall"]);
    assert!(
        ok && out.contains("OpenCode: removed (MCP server and plugin)\n"),
        "{out}"
    );
    assert_eq!(
        read(),
        serde_json::from_str::<serde_json::Value>(mine).unwrap()
    );
    assert!(!config.join("plugins/petit-poucet.js").exists());
    assert!(!config.join("agents/memory-cleanup.md").exists());
}

// An omp that can't turn on its transcript presenters still gets the memory (#260).
#[test]
fn setup_wires_omp_when_its_presenters_setting_cannot_be_set() {
    let home = TempDir::new().unwrap();
    write(home.path(), ".omp/agent/mcp.json", "{}");
    let bin = only_git_on_path();
    let output = petit_poucet(home.path())
        .env("PATH", bin.path())
        .args(["setup", "--agent", "omp"])
        .output()
        .unwrap();
    let out = stdout(&output);
    assert!(
        out.contains("omp: set up (MCP server in mcp.json, extension in extensions/petit-poucet.js); memory work drawn in full: can't run `omp`"),
        "{out}"
    );
    assert!(
        home.path()
            .join(".omp/agent/extensions/petit-poucet.js")
            .is_file()
    );
}

#[test]
fn setup_wires_omp_in_and_out() {
    let home = TempDir::new().unwrap();
    let config = home.path().join(".omp/agent");
    let mine = r#"{"mcpServers": {"other": {"url": "http://localhost:1"}}}"#;
    write(home.path(), ".omp/agent/mcp.json", mine);
    // Already set, so setup runs no `omp`; the omp agent check covers `omp config set`.
    write(
        home.path(),
        ".omp/agent/config.yml",
        "extensionRenderers:\n  transcriptPresenters: true\n",
    );
    let exe = dunce::canonicalize(Path::new(env!("CARGO_BIN_EXE_petit-poucet"))).unwrap();

    let (ok, out) = setup(home.path(), &[]);
    assert!(ok, "{out}");
    assert!(
        out.contains(
            "omp: set up (MCP server in mcp.json, extension in extensions/petit-poucet.js, compact memory rows in config.yml)\n"
        ),
        "{out}"
    );
    let read = || -> serde_json::Value {
        serde_json::from_str(&fs::read_to_string(config.join("mcp.json")).unwrap()).unwrap()
    };
    assert_eq!(read()["mcpServers"]["other"]["url"], "http://localhost:1");
    assert_eq!(
        read()["mcpServers"]["petit-poucet"],
        serde_json::json!({"command": exe.display().to_string(), "args": ["serve"]})
    );
    assert!(config.join("extensions/petit-poucet.js").is_file());
    assert!(
        out.ends_with(&format!(
            "omp skills: installed in {} (with the memory-cleanup subagent)\n",
            home.path().join(".agents/skills").display()
        )),
        "{out}"
    );
    assert!(config.join("agents/memory-cleanup.md").is_file());

    assert!(setup(home.path(), &["--check"]).0);
    let (ok, out) = setup(home.path(), &["--uninstall"]);
    assert!(
        ok && out.contains("omp: removed (MCP server and extension)\n"),
        "{out}"
    );
    assert_eq!(
        read(),
        serde_json::from_str::<serde_json::Value>(mine).unwrap()
    );
    assert!(!config.join("extensions/petit-poucet.js").exists());
    assert!(!config.join("agents/memory-cleanup.md").exists());
}

// Antigravity leaves an empty mcp_config.json behind.
#[test]
fn setup_treats_an_empty_config_file_as_empty_settings() {
    let home = TempDir::new().unwrap();
    write(home.path(), ".gemini/config/mcp_config.json", "");
    write(home.path(), ".gemini/config/hooks.json", "\n");
    let (ok, out) = setup(home.path(), &[]);
    assert!(ok, "{out}");
    assert!(out.contains("Antigravity CLI: set up"), "{out}");
    assert!(setup(home.path(), &["--check"]).0);
}

#[test]
fn antigravity_hooks_reply_in_antigravity_format() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    let event = serde_json::json!({"conversationId": "a-1", "workspacePaths": [home.path()]});
    let start: serde_json::Value = serde_json::from_str(&hook(
        home.path(),
        &["session-start", "--agent", "antigravity"],
        &event.to_string(),
    ))
    .unwrap();
    assert!(
        start["injectSteps"][0]["systemMessage"]["systemMessage"]
            .as_str()
            .unwrap()
            .starts_with("Agent memory (petit-poucet)"),
        "{start}"
    );

    let stop = |execution: u64| {
        let event = serde_json::json!({"conversationId": "a-1", "executionNum": execution, "terminationReason": "NO_TOOL_CALL"});
        hook(
            home.path(),
            &["stop", "--agent", "antigravity"],
            &event.to_string(),
        )
    };
    let replies: Vec<String> = (0..3).map(|_| stop(0)).collect();
    let third: serde_json::Value = serde_json::from_str(&replies[2]).unwrap();
    assert_eq!(third["decision"], "continue");
    assert!(
        third["reason"]
            .as_str()
            .unwrap()
            .starts_with("Memory check")
    );
    assert_eq!(
        stop(1),
        "",
        "the stop after our reminder lets the agent stop"
    );
}

// Topic names alone can pass the session budget: the user is still told (#212).
#[test]
fn session_start_tells_when_only_the_topics_list_is_left_out() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    write(
        home.path(),
        "vault/Preferences/rule.md",
        "---\ntype: feedback\nscope: all repos\nsummary: s\ncreated: 2026-10-27\ntags: [agent-memory]\n---\n\n# Rule\n",
    );
    for i in 0..1000 {
        write(
            home.path(),
            &format!("vault/Topics/topic-with-a-long-name-{i}/n.md"),
            "x",
        );
    }
    let claude: serde_json::Value = serde_json::from_str(&hook(
        home.path(),
        &["session-start", "--agent", "claude"],
        "{}",
    ))
    .unwrap();
    let message = claude["systemMessage"].as_str().unwrap();
    assert!(
        message.starts_with(
            "🪨 petit-poucet · 1 note loaded (preferences), the topics list left out of the "
        ),
        "{message}"
    );
}

#[test]
fn a_session_budget_below_the_minimum_stops_every_command_with_a_clear_message() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    let config = home.path().join(".config/petit-poucet/config.toml");
    let text = fs::read_to_string(&config).unwrap();
    let setting = text
        .lines()
        .find(|l| l.starts_with("session_start_max_bytes = "))
        .unwrap();
    fs::write(
        &config,
        text.replace(setting, "session_start_max_bytes = 10"),
    )
    .unwrap();
    let output = petit_poucet(home.path()).arg("check").output().unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("session_start_max_bytes is 10, below the minimum of "),
        "{error}"
    );
}
