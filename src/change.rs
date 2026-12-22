use std::fs;
use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::note::{self, Note, NoteType};
use crate::project::{self, IDENTITY_FILE};
use crate::vault::{INDEX_FILE, PROJECTS, Vault, write_atomic};
use crate::{checkouts, git, index, lock, short_name, usage};

// A note by its path, else by its slug, else by the one slug that starts with the name (the short names of the session view).
pub fn find_note<'a>(vault: &'a Vault, name: &str) -> Result<&'a Note, String> {
    let name = name.strip_suffix(".md").unwrap_or(name);
    if let Some(note) = vault.notes.iter().find(|n| n.path == name) {
        return Ok(note);
    }
    let prefix = format!("{name}-");
    // Agents put the folder from the Index heading in front of a short name (#253).
    let with_folder = name.contains('/');
    let key = |path: &'a str| {
        if with_folder {
            path
        } else {
            short_name::slug_of(path)
        }
    };
    let by_key = |keep: &dyn Fn(&str) -> bool| -> Vec<&Note> {
        vault.notes.iter().filter(|n| keep(key(&n.path))).collect()
    };
    let mut candidates = by_key(&|key| key == name);
    if candidates.is_empty() {
        candidates = by_key(&|key| key.starts_with(&prefix));
    }
    match candidates[..] {
        [] => Err(format!("no note at {name}")),
        [note] => Ok(note),
        _ => Err(format!(
            "{name} names several notes, use one full path: {}",
            candidates
                .iter()
                .map(|n| n.path.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

pub fn require_confirmation(note: &Note, user_confirmed: bool) -> Result<(), String> {
    let is_rule = note
        .frontmatter
        .as_ref()
        .is_ok_and(|fm| fm.note_type == NoteType::Feedback);
    if is_rule && !user_confirmed {
        return Err(format!(
            "{} is a rule the user stated: ask the user, then retry with user_confirmed: true",
            note.path
        ));
    }
    Ok(())
}

// Every change ends the same way: regenerate the Index, then commit what changed.
// Returns the reloaded vault and, when the commit failed, a line for the reply.
pub fn finish(
    config: &Config,
    mut changed: Vec<String>,
    message: &str,
) -> Result<(Vault, Option<String>), String> {
    let root = &config.vault;
    let vault = Vault::load(root)?;
    write_atomic(&root.join(INDEX_FILE), &index::generate(&vault))?;
    if !config.git_autocommit {
        return Ok((vault, None));
    }
    changed.push(INDEX_FILE.to_string());
    changed.extend(usage::to_commit(root).map(str::to_string));
    let paths: Vec<&str> = changed.iter().map(String::as_str).collect();
    let warning = git::commit(root, &paths, message)
        .err()
        .map(|e| format!("not committed: {e}"));
    Ok((vault, warning))
}

// Applies `rewrite` to the body of every other note that links to `target`; returns the files it changed.
pub fn rewrite_links(
    vault: &Vault,
    target: &str,
    rewrite: impl Fn(&str) -> String,
) -> Result<Vec<String>, String> {
    let mut changed = Vec::new();
    for note in &vault.notes {
        if note.path == target || !note::links(&note.body).any(|link| link == target) {
            continue;
        }
        let file = format!("{}.md", note.path);
        let text = fs::read_to_string(vault.root.join(&file)).map_err(|e| e.to_string())?;
        write_atomic(
            &vault.root.join(&file),
            &note::rewrite_body(&text, &rewrite),
        )?;
        changed.push(file);
    }
    Ok(changed)
}

pub fn list(files: &[String]) -> String {
    files
        .iter()
        .map(|f| format!("[[{}]]", f.strip_suffix(".md").unwrap_or(f)))
        .collect::<Vec<_>>()
        .join(", ")
}

// The project a working directory belongs to; records its git remote when the project has none yet.
pub fn identify(config: &Config, vault: &Vault, dir: &Path, agent: &str) -> Option<String> {
    let root = &vault.root;
    // Another session may have recorded a remote since `vault` was loaded: resolve again under the lock.
    let _lock = match lock::vault(root) {
        Ok(lock) => lock,
        Err(e) => {
            eprintln!("petit-poucet: project not identified from the vault on disk: {e}");
            return None;
        }
    };
    let fresh = match Vault::load(root) {
        Ok(vault) => vault,
        Err(e) => {
            eprintln!("petit-poucet: project not identified from the vault on disk: {e}");
            return None;
        }
    };
    let key = project::resolve(&fresh.projects, dir)?.to_string();
    let found = fresh.projects.iter().find(|p| p.key == key)?;
    // Only a session in the project knows where it is checked out: `check` resolves the paths its notes name there.
    let checkout = git::toplevel(dir).map_or_else(|| dir.to_path_buf(), PathBuf::from);
    if let Err(e) = checkouts::record(root, &key, &checkout) {
        eprintln!("petit-poucet: checkout of {key} not recorded: {e}");
    }
    if let (Some(remotes), Ok(identity)) = (project::missing_remotes(found, dir), &found.identity) {
        let file = format!("{PROJECTS}/{key}/{IDENTITY_FILE}");
        let saved = project::render_identity(&remotes, &identity.folders)
            .and_then(|text| write_atomic(&root.join(&file), &text))
            .and_then(|()| match config.git_autocommit {
                true => git::commit(root, &[&file], &format!("identify: {file} ({agent})")),
                false => Ok(()),
            });
        if let Err(e) = saved {
            eprintln!("petit-poucet: remote of {key} not recorded: {e}");
        }
    }
    Some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault_of(paths: &[&str]) -> (tempfile::TempDir, Vault) {
        let tmp = tempfile::tempdir().unwrap();
        for path in paths {
            let file = tmp.path().join(format!("{path}.md"));
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "x").unwrap();
        }
        let vault = Vault::load(tmp.path()).unwrap();
        (tmp, vault)
    }

    fn found(vault: &Vault, name: &str) -> Result<String, String> {
        find_note(vault, name).map(|n| n.path.clone())
    }

    #[test]
    fn a_note_is_found_by_path_slug_or_unique_slug_prefix() {
        let (_tmp, vault) = vault_of(&[
            "Preferences/always-run-the-full-test-suite",
            "Projects/app/deploy-steps",
            "Preferences/use-tabs-in-go-files",
            "Preferences/use-tabs-in-makefiles",
            "Preferences/use",
        ]);
        let suite = "Preferences/always-run-the-full-test-suite";
        assert_eq!(found(&vault, suite).as_deref(), Ok(suite));
        assert_eq!(found(&vault, &format!("{suite}.md")).as_deref(), Ok(suite));
        assert_eq!(
            found(&vault, "deploy-steps").as_deref(),
            Ok("Projects/app/deploy-steps")
        );
        assert_eq!(found(&vault, "always-run-the-full").as_deref(), Ok(suite));
        assert_eq!(
            found(&vault, "Preferences/always-run-the-full").as_deref(),
            Ok(suite),
            "a short name written with its folder"
        );
        assert!(
            found(&vault, "Projects/always-run-the-full").is_err(),
            "the folder must be the note's"
        );
        assert_eq!(
            found(&vault, "use").as_deref(),
            Ok("Preferences/use"),
            "the exact slug wins over longer ones"
        );
    }

    #[test]
    fn an_ambiguous_or_unknown_name_is_an_error_naming_the_candidates() {
        let (_tmp, vault) = vault_of(&[
            "Preferences/use-tabs-in-go-files",
            "Projects/app/use-tabs-in-makefiles",
            "Preferences/style",
            "Topics/lab/style",
        ]);
        let error = found(&vault, "use-tabs").unwrap_err();
        assert!(
            error.contains("Preferences/use-tabs-in-go-files")
                && error.contains("Projects/app/use-tabs-in-makefiles"),
            "{error}"
        );
        let error = found(&vault, "style").unwrap_err();
        assert!(
            error.contains("Preferences/style") && error.contains("Topics/lab/style"),
            "{error}"
        );
        assert_eq!(
            found(&vault, "nothing-here"),
            Err("no note at nothing-here".to_string())
        );
        assert!(found(&vault, "").is_err());
        assert!(
            found(&vault, "use-tab").is_err(),
            "a prefix must end at a word"
        );
    }

    fn identity(root: &Path, key: &str, remotes: &str) {
        let dir = root.join(PROJECTS).join(key);
        fs::create_dir_all(&dir).unwrap();
        let text =
            format!("---\ntype: project-identity\nremotes: {remotes}\nfolders: [{key}]\n---\n");
        fs::write(dir.join(IDENTITY_FILE), text).unwrap();
    }

    fn checkout(parent: &Path, name: &str, remote: &str) -> std::path::PathBuf {
        let dir = parent.join(name);
        fs::create_dir_all(&dir).unwrap();
        git::init(&dir).unwrap();
        std::process::Command::new("git")
            .args([
                "-C",
                dir.to_str().unwrap(),
                "remote",
                "add",
                "origin",
                remote,
            ])
            .status()
            .unwrap();
        dir
    }

    #[test]
    fn a_project_without_remotes_learns_them_from_its_checkout() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("vault");
        identity(&root, "migrated", "[]");
        identity(&root, "known", "[github.com/me/known]");
        let config = Config {
            git_autocommit: false,
            ..Config::new(root.clone())
        };
        let vault = Vault::load(&root).unwrap();

        let migrated = checkout(tmp.path(), "migrated", "git@github.com:me/migrated.git");
        assert_eq!(
            identify(&config, &vault, &migrated, "test").as_deref(),
            Some("migrated")
        );
        let text = fs::read_to_string(root.join("Projects/migrated/_project.md")).unwrap();
        assert!(text.contains("github.com/me/migrated"), "{text}");

        // Same folder name, other repo: matched by folder, but never merged into the known remotes.
        let other = checkout(
            &tmp.path().join("elsewhere"),
            "known",
            "git@github.com:someone/else.git",
        );
        identify(&config, &vault, &other, "test");
        let text = fs::read_to_string(root.join("Projects/known/_project.md")).unwrap();
        assert!(!text.contains("someone/else"), "{text}");
    }

    fn two_stale_vaults(root: &Path) -> (Config, Vault, Vault) {
        identity(root, "app", "[]");
        let config = Config {
            git_autocommit: false,
            ..Config::new(root.to_path_buf())
        };
        (
            config,
            Vault::load(root).unwrap(),
            Vault::load(root).unwrap(),
        )
    }

    fn toplevel(dir: &Path) -> PathBuf {
        PathBuf::from(git::toplevel(dir).unwrap())
    }

    #[test]
    fn a_stale_vault_does_not_claim_a_project_another_remote_identified() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("vault");
        let (config, first, stale) = two_stale_vaults(&root);
        let a = checkout(&tmp.path().join("one"), "app", "git@github.com:me/app.git");
        assert_eq!(
            identify(&config, &first, &a, "test").as_deref(),
            Some("app")
        );

        let b = checkout(
            &tmp.path().join("two"),
            "app",
            "git@github.com:other/app.git",
        );
        assert_eq!(identify(&config, &stale, &b, "test"), None);
        let text = fs::read_to_string(root.join("Projects/app/_project.md")).unwrap();
        assert!(text.contains("github.com/me/app"), "{text}");
        assert!(!text.contains("other/app"), "{text}");
        assert_eq!(checkouts::load(&root).get("app"), Some(&toplevel(&a)));
    }

    #[test]
    fn a_stale_vault_still_records_another_checkout_of_the_same_remote() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("vault");
        let (config, first, stale) = two_stale_vaults(&root);
        let a = checkout(&tmp.path().join("one"), "app", "git@github.com:me/app.git");
        assert_eq!(
            identify(&config, &first, &a, "test").as_deref(),
            Some("app")
        );

        let b = checkout(&tmp.path().join("two"), "app", "https://github.com/me/app");
        assert_eq!(
            identify(&config, &stale, &b, "test").as_deref(),
            Some("app")
        );
        assert_eq!(checkouts::load(&root).get("app"), Some(&toplevel(&b)));
    }
}
