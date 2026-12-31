mod common;

use std::fs;

use common::{git_log, git_status, petit_poucet};
use serde_json::json;
use tempfile::TempDir;

#[test]
fn session_start_commits_to_the_vault_with_git_selectors_inherited() {
    let caller_home = TempDir::new().unwrap();
    let caller = caller_home.path().join("caller");
    petit_poucet(caller_home.path())
        .arg("init")
        .arg(&caller)
        .assert()
        .success();
    fs::write(caller.join("caller-only.txt"), "leave this untracked").unwrap();
    let caller_log = git_log(&caller);
    let git_dir = caller.join(".git");
    let config = fs::read(git_dir.join("config")).unwrap();
    let index = fs::read(git_dir.join("index")).unwrap();

    for (selector, path) in [
        ("GIT_DIR", git_dir.clone()),
        ("GIT_WORK_TREE", caller.clone()),
        ("GIT_INDEX_FILE", git_dir.join("index")),
    ] {
        let home = TempDir::new().unwrap();
        let vault = home.path().join("vault");
        petit_poucet(home.path())
            .arg("init")
            .arg(&vault)
            .assert()
            .success();
        fs::write(vault.join("outside.txt"), "changed outside petit-poucet").unwrap();

        petit_poucet(home.path())
            .current_dir(&caller)
            .env(selector, path)
            .args(["hook", "session-start", "--agent", "claude"])
            .write_stdin(json!({"cwd": caller, "source": "startup"}).to_string())
            .assert()
            .success();

        assert_eq!(
            git_log(&caller),
            caller_log,
            "{selector} changed caller history"
        );
        assert_eq!(
            fs::read(git_dir.join("config")).unwrap(),
            config,
            "{selector} changed caller config"
        );
        assert_eq!(
            fs::read(git_dir.join("index")).unwrap(),
            index,
            "{selector} changed caller index"
        );
        assert_eq!(
            git_log(&vault),
            "sync: notes changed outside petit-poucet\ninit: vault\n",
            "{selector}"
        );
        assert_eq!(git_status(&vault), "", "{selector}");
    }
}
