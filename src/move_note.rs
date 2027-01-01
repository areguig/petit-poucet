use std::fs;

use schemars::JsonSchema;
use serde::Deserialize;

use crate::change;
use crate::config::Config;
use crate::note::{self, Place};
use crate::vault::{PREFERENCES, PROJECTS, TOPICS, Vault, write_atomic};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MoveRequest {
    pub path: String,
    /// `Preferences/<name>`, `Projects/<project>/<name>` or `Topics/<topic>/<name>`, without `.md`; `<name>` in lowercase letters, digits and hyphens.
    pub new_path: String,
    /// Required to move a `feedback` note to another scope: set only after the user confirmed.
    #[serde(default)]
    pub user_confirmed: bool,
}

// Returns the reply and the other notes whose links were rewritten.
pub fn move_note(
    config: &Config,
    req: MoveRequest,
    agent: &str,
) -> Result<(String, Vec<String>), String> {
    let vault = Vault::load(&config.vault)?;
    let note = change::find_note(&vault, &req.path)?;
    let (old, new) = (note.path.as_str(), req.new_path.trim_end_matches(".md"));
    check_destination(&vault, new)?;

    let place = Place::of(new);
    let old_file = vault.root.join(format!("{old}.md"));
    let text = match &note.frontmatter {
        // A project or topic key can equal another place's scope, so the scope alone does not tell a re-scoping (#287).
        Ok(fm) if note.place() != place || fm.scope != place.scope() => {
            change::require_confirmation(note, req.user_confirmed)?;
            let mut fm = fm.clone();
            fm.scope = place.scope().to_string();
            fm.updated = Some(jiff::Zoned::now().date());
            // A condition belongs to a preference: another scope would load the note in every session of it (#287).
            if place != Place::Preferences {
                fm.applies_when = None;
            }
            note::render(&fm, &note.body)?
        }
        _ => fs::read_to_string(&old_file).map_err(|e| e.to_string())?,
    };
    let relink =
        |body: &str| note::map_links(body, |target| (target == old).then(|| new.to_string()));
    let new_file = vault.root.join(format!("{new}.md"));
    fs::create_dir_all(new_file.parent().unwrap()).map_err(|e| e.to_string())?;
    write_atomic(&new_file, &note::rewrite_body(&text, relink))?;
    fs::remove_file(&old_file).map_err(|e| e.to_string())?;
    let others = vault.notes.iter().filter(|n| n.path != old);
    let relinked = change::rewrite_links(&vault.root, others, |link| link == old, relink)?;

    let mut changed = vec![format!("{old}.md"), format!("{new}.md")];
    changed.extend(relinked.iter().cloned());
    let (_, warning) = change::finish(config, changed, &format!("move: {old} -> {new} ({agent})"))?;
    let mut reply = vec![format!("moved {old} to {new}")];
    if !relinked.is_empty() {
        reply.push(format!("links updated in: {}", change::list(&relinked)));
    }
    reply.extend(warning);
    Ok((reply.join("\n"), relinked))
}

fn check_destination(vault: &Vault, new: &str) -> Result<(), String> {
    let known_project = |key: &str| {
        vault
            .projects
            .iter()
            .any(|p| p.key == key && p.identity.is_ok())
    };
    let valid = match new.split('/').collect::<Vec<_>>()[..] {
        [PREFERENCES, name] => note::is_slug(name),
        [PROJECTS, key, name] => note::is_slug(name) && known_project(key),
        [TOPICS, key, name] => note::is_slug(name) && note::is_slug(key),
        _ => false,
    };
    if !valid {
        return Err(format!(
            "new_path must be {PREFERENCES}/<name>, {PROJECTS}/<known project>/<name> or {TOPICS}/<topic>/<name>, with <name> and <topic> in lowercase letters, digits and hyphens"
        ));
    }
    if vault.root.join(format!("{new}.md")).exists() {
        return Err(format!("{new} already exists"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note::Note;
    use crate::vault::INDEX_FILE;

    fn vault() -> (tempfile::TempDir, Config) {
        let tmp = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = tmp.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        let note = |note_type: &str, scope: &str, body: &str| {
            format!(
                "---\ntype: {note_type}\nscope: {scope}\nsummary: s\ncreated: 2026-09-24\ntags: [agent-memory]\n---\n\n{body}\n"
            )
        };
        write(
            "Projects/app/_project.md",
            "---\ntype: project-identity\nfolders: [app]\n---\n",
        );
        // memory_save names a project after the repo's own folder, which may be no slug at all (#293).
        write(
            "Projects/My Project/_project.md",
            "---\ntype: project-identity\nfolders: [My Project]\n---\n",
        );
        write(
            "Preferences/rule.md",
            &note("feedback", "all repos", "# Rule"),
        );
        write(
            "Preferences/fact.md",
            &note("reference", "all repos", "# Fact"),
        );
        write(
            "Preferences/other.md",
            &note(
                "reference",
                "all repos",
                "See [[Preferences/fact#Part|the fact]].",
            ),
        );
        write(
            "Preferences/self.md",
            &note(
                "reference",
                "all repos",
                "See [[Preferences/self#Examples|examples]] and [[Preferences/other]].",
            ),
        );
        let config = Config {
            git_autocommit: false,
            ..Config::new(tmp.path().to_path_buf())
        };
        (tmp, config)
    }

    fn request(path: &str, new_path: &str) -> MoveRequest {
        MoveRequest {
            path: path.into(),
            new_path: new_path.into(),
            user_confirmed: false,
        }
    }

    #[test]
    fn moves_into_a_project_and_rewrites_links() {
        let (tmp, config) = vault();
        let (reply, _) = move_note(
            &config,
            request("Preferences/fact", "Projects/app/fact"),
            "test",
        )
        .unwrap();
        assert_eq!(
            reply,
            "moved Preferences/fact to Projects/app/fact\nlinks updated in: [[Preferences/other]]"
        );
        assert!(!tmp.path().join("Preferences/fact.md").exists());
        let moved = fs::read_to_string(tmp.path().join("Projects/app/fact.md")).unwrap();
        let fm = Note::parse("Projects/app/fact".into(), &moved)
            .frontmatter
            .unwrap();
        assert_eq!(fm.scope, "app");
        assert!(fm.updated.is_some());
        let other = fs::read_to_string(tmp.path().join("Preferences/other.md")).unwrap();
        assert!(
            other.contains("[[Projects/app/fact#Part|the fact]]"),
            "{other}"
        );
        let index = fs::read_to_string(tmp.path().join(INDEX_FILE)).unwrap();
        assert!(index.contains("[[Projects/app/fact]]") && !index.contains("[[Preferences/fact]]"));
    }

    #[test]
    fn renaming_keeps_the_file_as_is() {
        let (tmp, config) = vault();
        let before = fs::read_to_string(tmp.path().join("Preferences/rule.md")).unwrap();
        move_note(
            &config,
            request("Preferences/rule", "Preferences/commit-rule"),
            "test",
        )
        .unwrap();
        let after = fs::read_to_string(tmp.path().join("Preferences/commit-rule.md")).unwrap();
        assert_eq!(after, before, "same scope: no confirmation, no rewrite");
    }

    // Code examples keep the old path, prose follows the move (#276).
    #[test]
    fn a_move_leaves_links_inside_code_alone() {
        let (tmp, config) = vault();
        let body = "# Self\n\nProse [[Preferences/self#Examples|examples]] here.\n\nUse `[[ -n \"$x\" ]]` in bash, not [[Preferences/self]].\n\n```sh\n[[Preferences/self#Examples|examples]]\n```\n\n    [[Preferences/self#Examples|examples]]\n";
        fs::write(
            tmp.path().join("Preferences/self.md"),
            format!(
                "---\ntype: reference\nscope: all repos\nsummary: s\ncreated: 2026-09-24\ntags: [agent-memory]\n---\n\n{body}"
            ),
        )
        .unwrap();
        move_note(
            &config,
            request("Preferences/self", "Preferences/renamed"),
            "test",
        )
        .unwrap();
        let moved = fs::read_to_string(tmp.path().join("Preferences/renamed.md")).unwrap();
        let expected = body.replacen(
            "Prose [[Preferences/self#Examples|examples]] here.\n\nUse `[[ -n \"$x\" ]]` in bash, not [[Preferences/self]].",
            "Prose [[Preferences/renamed#Examples|examples]] here.\n\nUse `[[ -n \"$x\" ]]` in bash, not [[Preferences/renamed]].",
            1,
        );
        assert!(moved.ends_with(&expected), "{moved}");
    }

    #[test]
    fn a_rename_rewrites_the_note_s_own_links() {
        let (tmp, config) = vault();
        move_note(
            &config,
            request("Preferences/self", "Preferences/renamed"),
            "test",
        )
        .unwrap();
        let moved = fs::read_to_string(tmp.path().join("Preferences/renamed.md")).unwrap();
        assert!(
            moved.contains(
                "See [[Preferences/renamed#Examples|examples]] and [[Preferences/other]]."
            ),
            "{moved}"
        );
    }

    #[test]
    fn a_move_to_another_scope_rewrites_the_note_s_own_links() {
        let (tmp, config) = vault();
        move_note(
            &config,
            request("Preferences/self", "Projects/app/self"),
            "test",
        )
        .unwrap();
        let moved = fs::read_to_string(tmp.path().join("Projects/app/self.md")).unwrap();
        assert_eq!(
            Note::parse("Projects/app/self".into(), &moved)
                .frontmatter
                .unwrap()
                .scope,
            "app"
        );
        assert!(
            moved
                .contains("See [[Projects/app/self#Examples|examples]] and [[Preferences/other]]."),
            "{moved}"
        );
    }

    #[test]
    fn moving_a_user_rule_to_another_scope_needs_confirmation() {
        let (_tmp, config) = vault();
        let err = move_note(
            &config,
            request("Preferences/rule", "Projects/app/rule"),
            "test",
        )
        .unwrap_err();
        assert!(err.contains("user_confirmed"), "{err}");
        let mut confirmed = request("Preferences/rule", "Projects/app/rule");
        confirmed.user_confirmed = true;
        move_note(&config, confirmed, "test").unwrap();
    }

    #[test]
    fn refuses_bad_destinations() {
        let (_tmp, config) = vault();
        for (new_path, expected) in [
            ("Preferences/fact", "already exists"),
            ("Projects/unknown/fact", "known project"),
            ("Projects/app/_project", "known project"),
            ("Preferences/../x", "new_path must be"),
            ("Elsewhere/fact", "new_path must be"),
            ("Topics/Bad Name/fact", "new_path must be"),
            ("Topics//fact", "new_path must be"),
            ("Preferences/", "new_path must be"),
            ("Preferences/.hidden", "new_path must be"),
            ("Preferences/Fact Renamed", "new_path must be"),
            ("Preferences/x]]\n- [[y", "new_path must be"),
            (r"Preferences/a\..\escaped", "new_path must be"),
        ] {
            let err =
                move_note(&config, request("Preferences/other", new_path), "test").unwrap_err();
            assert!(err.contains(expected), "{new_path}: {err}");
        }
    }

    // A project keeps the key memory_save gave it: a note enters it and is renamed inside it (#293).
    #[test]
    fn a_move_into_and_within_a_project_whose_key_is_not_a_slug_is_allowed() {
        let (tmp, config) = vault();
        move_note(
            &config,
            request("Preferences/fact", "Projects/My Project/fact"),
            "test",
        )
        .unwrap();
        move_note(
            &config,
            request(
                "Projects/My Project/fact",
                "Projects/My Project/fact-renamed",
            ),
            "test",
        )
        .unwrap();
        assert!(!tmp.path().join("Preferences/fact.md").exists());
        assert!(
            tmp.path()
                .join("Projects/My Project/fact-renamed.md")
                .is_file()
        );
    }

    #[test]
    fn moving_a_preference_to_another_scope_clears_its_applies_when() {
        let (tmp, config) = vault();
        let file = tmp.path().join("Preferences/rule.md");
        let text = fs::read_to_string(&file).unwrap();
        fs::write(
            &file,
            text.replace(
                "tags: [agent-memory]",
                "tags: [agent-memory]\napplies_when: when editing Rust",
            ),
        )
        .unwrap();
        let mut confirmed = request("Preferences/rule", "Projects/app/rule");
        confirmed.user_confirmed = true;
        move_note(&config, confirmed, "test").unwrap();
        let moved = fs::read_to_string(tmp.path().join("Projects/app/rule.md")).unwrap();
        assert!(moved.contains("scope: app\n"), "{moved}");
        assert!(!moved.contains("applies_when"), "{moved}");
    }

    #[test]
    fn places_that_share_a_scope_string_are_still_different_scopes() {
        let (tmp, config) = vault();
        let write = |path: &str, text: &str| {
            let path = tmp.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write(
            "Projects/all repos/_project.md",
            "---\ntype: project-identity\nfolders: [all repos]\n---\n",
        );
        for (from, scope, to) in [
            (
                "Preferences/conditional",
                "all repos",
                "Projects/all repos/conditional",
            ),
            ("Topics/app/conditional", "app", "Projects/app/conditional"),
        ] {
            write(
                &format!("{from}.md"),
                &format!(
                    "---\ntype: feedback\nscope: {scope}\nsummary: s\ncreated: 2026-09-24\ntags: [agent-memory]\napplies_when: when editing Rust\n---\n\n# Conditional\n"
                ),
            );
            let err = move_note(&config, request(from, to), "test").unwrap_err();
            assert!(err.contains("user_confirmed"), "{from}: {err}");
            let mut confirmed = request(from, to);
            confirmed.user_confirmed = true;
            move_note(&config, confirmed, "test").unwrap();
            let moved = fs::read_to_string(tmp.path().join(format!("{to}.md"))).unwrap();
            assert!(!moved.contains("applies_when"), "{moved}");
        }
    }

    #[test]
    fn a_rename_corrects_a_scope_that_does_not_match_the_folder() {
        let (tmp, config) = vault();
        let file = tmp.path().join("Preferences/fact.md");
        let text = fs::read_to_string(&file).unwrap();
        fs::write(&file, text.replace("scope: all repos", "scope: app")).unwrap();
        move_note(
            &config,
            request("Preferences/fact", "Preferences/renamed"),
            "test",
        )
        .unwrap();
        let moved = fs::read_to_string(tmp.path().join("Preferences/renamed.md")).unwrap();
        assert!(moved.contains("scope: all repos\n"), "{moved}");
    }

    #[test]
    fn an_empty_topic_leaves_the_vault_untouched() {
        let (tmp, config) = vault();
        let files = ["Preferences/fact.md", "Preferences/other.md", INDEX_FILE];
        let read = || files.map(|f| fs::read(tmp.path().join(f)).ok());
        let before = read();
        let err =
            move_note(&config, request("Preferences/fact", "Topics//fact"), "test").unwrap_err();
        assert!(err.contains("new_path must be"), "{err}");
        assert_eq!(read(), before);
        assert!(!tmp.path().join("Topics").exists());
    }

    #[test]
    fn moves_into_a_new_topic() {
        let (tmp, config) = vault();
        move_note(
            &config,
            request("Preferences/fact", "Topics/homelab/fact"),
            "test",
        )
        .unwrap();
        let moved = fs::read_to_string(tmp.path().join("Topics/homelab/fact.md")).unwrap();
        assert_eq!(
            Note::parse("Topics/homelab/fact".into(), &moved)
                .frontmatter
                .unwrap()
                .scope,
            "homelab"
        );
    }
}
