use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;

use crate::config::Limits;
use crate::note::{self, Place, REQUIRED_TAG};
use crate::project::IDENTITY_FILE;
use crate::sync_conflict::{self, Conflict};
use crate::vault::{INDEX_FILE, PREFERENCES, PROJECTS, TOPICS, Vault};
use crate::{change, checkouts, context, duplicates, index, secrets, stale_paths};

// A note is one short fact; past this the body is probably several facts or history.
pub const MAX_BODY_CHARS: usize = 1500;

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warning,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Issue {
    pub file: String,
    pub level: Level,
    pub message: String,
}

impl Issue {
    fn error(file: impl Into<String>, message: impl Into<String>) -> Issue {
        Issue {
            file: file.into(),
            level: Level::Error,
            message: message.into(),
        }
    }
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let level = match self.level {
            Level::Error => "error",
            Level::Warning => "warning",
        };
        write!(f, "{}: {level}: {}", self.file, self.message)
    }
}

pub fn check(vault: &Vault, limits: &Limits) -> Vec<Issue> {
    let mut issues = Vec::new();

    for note in &vault.notes {
        let file = format!("{}.md", note.path);
        let mut error = |message: String| issues.push(Issue::error(&file, message));
        let place = note.place();
        // A topic key is a scope and a link target: it must be what memory_save would write, even when the note
        // cannot be parsed at all (#287).
        if let Place::Topic(key) = place
            && !note::is_slug(key)
        {
            error(format!(
                "topic key `{key}` must be lowercase letters, digits and hyphens"
            ));
        }
        match &note.frontmatter {
            Err(e) => error(format!("frontmatter: {e}")),
            Ok(fm) => {
                match fm.summary.as_deref().map(str::trim) {
                    None | Some("") => error("missing summary".into()),
                    Some(s) if s.contains('\n') => error("summary must be one line".into()),
                    _ => {}
                }
                let expected_scope = place.scope();
                if fm.scope != expected_scope {
                    error(format!(
                        "scope is `{}`, expected `{expected_scope}`",
                        fm.scope
                    ));
                }
                if fm.updated.is_some_and(|updated| updated < fm.created) {
                    error("updated is before created".into());
                }
                if !fm.tags.iter().any(|t| t == REQUIRED_TAG) {
                    error(format!("tags must include `{REQUIRED_TAG}`"));
                }
                // memory_save refuses both; a hand-edited or moved note can still carry them (#287).
                if let Some(when) = fm
                    .applies_when
                    .as_deref()
                    .map(str::trim)
                    .filter(|when| !when.is_empty())
                {
                    if place != Place::Preferences {
                        error("applies_when is only for preferences (scope `all repos`)".into());
                    }
                    if when.contains('\n') {
                        error("applies_when must be one line".into());
                    }
                }
            }
        }
        if !note.body.contains("**Why:**") {
            error("missing **Why:** line".into());
        }
        for message in note::links(&note.body).filter_map(|target| broken_link(vault, target)) {
            error(message);
        }
        let tags = note.frontmatter.as_ref().map_or(&[][..], |fm| &fm.tags);
        if let Some(kind) = secrets::find(&note.body)
            .or_else(|| secrets::find(note.summary()?))
            .or_else(|| tags.iter().find_map(|tag| secrets::find(tag)))
        {
            error(format!("looks like a secret ({kind})"));
        }
        let max = limits.summary_max_chars;
        if note.summary().is_some_and(|s| s.chars().count() > max) {
            issues.push(Issue {
                file: file.clone(),
                level: Level::Warning,
                message: format!(
                    "summary over {max} characters: one short fact per note, split or shorten it"
                ),
            });
        }
        if let Some(renamed) = renamed_title(note) {
            issues.push(Issue {
                file: file.clone(),
                level: Level::Warning,
                message: format!(
                    "file name no longer matches the title: rename it with memory_move to {renamed}"
                ),
            });
        }
        if note.body.chars().count() > MAX_BODY_CHARS {
            issues.push(Issue {
                file,
                level: Level::Warning,
                message: format!(
                    "longer than {MAX_BODY_CHARS} characters: one short fact per note"
                ),
            });
        }
    }

    for (note, path, checkout) in stale_paths::find(&vault.notes, &checkouts::load(&vault.root)) {
        issues.push(Issue {
            file: format!("{}.md", note.path),
            level: Level::Warning,
            message: format!("names `{path}`, missing from {}", checkout.display()),
        });
    }

    for (file, message) in context::over_budget(vault, limits.session_start_max_bytes) {
        issues.push(Issue {
            file,
            level: Level::Warning,
            message,
        });
    }

    // One short line per note after its group's first: a big group never makes a line too long for a review page.
    for group in duplicates::groups(&vault.notes) {
        for note in &group[1..] {
            issues.push(Issue {
                file: format!("{}.md", note.path),
                level: Level::Warning,
                message: format!(
                    "near-duplicate of [[{}]]: merge them if they say the same",
                    group[0].path
                ),
            });
        }
    }

    let mut remotes: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for project in &vault.projects {
        let file = format!("{PROJECTS}/{}/{IDENTITY_FILE}", project.key);
        match &project.identity {
            Err(e) => issues.push(Issue::error(file, e)),
            Ok(id) => {
                for remote in &id.remotes {
                    remotes
                        .entry(crate::project::normalise_remote(remote))
                        .or_default()
                        .push(&project.key);
                }
            }
        }
    }
    for (remote, keys) in remotes.into_iter().filter(|(_, k)| k.len() > 1) {
        for key in &keys {
            issues.push(Issue::error(
                format!("{PROJECTS}/{key}/{IDENTITY_FILE}"),
                format!("remote {remote} is claimed by projects {}", keys.join(", ")),
            ));
        }
    }

    for file in &vault.stray {
        issues.push(Issue::error(
            file,
            format!("not in {PREFERENCES}/, {PROJECTS}/<project>/ or {TOPICS}/<topic>/"),
        ));
    }

    for conflict in &vault.conflicts {
        issues.push(conflict_issue(vault, conflict));
    }

    check_index(vault, &mut issues);
    issues.sort();
    issues
}

// Agents may link by the short name the session view shows, which only a full path keeps working (#246).
pub fn broken_link(vault: &Vault, target: &str) -> Option<String> {
    let path = target.strip_suffix(".md").unwrap_or(target);
    if vault.has_note(path) || vault.root.join(target).is_file() {
        return None;
    }
    Some(match change::find_note(vault, target) {
        Ok(note) => format!(
            "broken link [[{target}]]: use the full path [[{}]]",
            note.path
        ),
        Err(_) => format!("broken link [[{target}]]"),
    })
}

// Syncthing keeps the most recently modified version under the original name, so a copy is the older one.
fn conflict_issue(vault: &Vault, conflict: &Conflict) -> Issue {
    let original = &conflict.original;
    let message = match fs::read_to_string(vault.root.join(original)) {
        _ if conflict.in_identity() => format!(
            "sync conflict copy of {original} that petit-poucet could not merge: copy the remotes and folders it adds into {original} by hand, then delete the copy"
        ),
        _ if !conflict.in_note() => format!(
            "older sync conflict copy of {original}: the newer version is in use, memory_delete the copy"
        ),
        Ok(text) => {
            let copy = fs::read_to_string(vault.root.join(&conflict.copy)).unwrap_or_default();
            let only_here = sync_conflict::lines_only_in(&copy, &text);
            format!(
                "older sync conflict copy of {original} (lines only in this copy: {only_here}): merge what is worth keeping into the note with memory_save, then memory_delete the copy"
            )
        }
        Err(_) => format!(
            "sync conflict copy of {original}, which was deleted on another machine: this copy is the only version left, restore it with memory_save or memory_delete it"
        ),
    };
    Issue {
        file: conflict.copy.clone(),
        level: match conflict.in_note() || conflict.in_identity() {
            true => Level::Error,
            false => Level::Warning,
        },
        message,
    }
}

fn check_index(vault: &Vault, issues: &mut Vec<Issue>) {
    let Ok(current) = fs::read_to_string(vault.root.join(INDEX_FILE)) else {
        issues.push(Issue::error(INDEX_FILE, "missing"));
        return;
    };
    if current == index::generate(vault) {
        return;
    }
    let listed: BTreeSet<&str> = note::links(&current).collect();
    let mut detailed = false;
    for path in listed.iter().filter(|p| !vault.has_note(p)) {
        issues.push(Issue::error(
            INDEX_FILE,
            format!("lists missing note [[{path}]]"),
        ));
        detailed = true;
    }
    for note in vault
        .notes
        .iter()
        .filter(|n| !listed.contains(n.path.as_str()))
    {
        issues.push(Issue::error(
            INDEX_FILE,
            format!("does not list [[{}]]", note.path),
        ));
        detailed = true;
    }
    if !detailed {
        issues.push(Issue::error(INDEX_FILE, "out of date"));
    }
}

// An update can change the title but never renames the file; a few words reworded is not worth a rename.
fn renamed_title(note: &note::Note) -> Option<String> {
    let (folder, name) = note.path.rsplit_once('/')?;
    let slug = slug::slugify(note.title());
    let title_words: BTreeSet<&str> = slug.split('-').collect();
    let name_words: Vec<&str> = name.split('-').collect();
    let kept = name_words
        .iter()
        .filter(|w| title_words.contains(*w))
        .count();
    (!slug.is_empty() && kept * 2 < name_words.len()).then(|| format!("{folder}/{slug}"))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn limits() -> Limits {
        crate::config::Config::new(std::path::PathBuf::new()).limits
    }

    #[test]
    fn a_link_by_short_name_is_broken_and_names_the_full_path() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join(PREFERENCES)).unwrap();
        fs::write(
            tmp.path().join(format!(
                "{PREFERENCES}/commit-rules-and-their-exceptions.md"
            )),
            "x",
        )
        .unwrap();
        let vault = Vault::load(tmp.path()).unwrap();
        assert_eq!(
            broken_link(&vault, "commit-rules-and-their"),
            Some("broken link [[commit-rules-and-their]]: use the full path [[Preferences/commit-rules-and-their-exceptions]]".into())
        );
        assert_eq!(
            broken_link(&vault, "nowhere"),
            Some("broken link [[nowhere]]".into())
        );
        assert_eq!(
            broken_link(&vault, "Preferences/commit-rules-and-their-exceptions"),
            None
        );
    }

    #[test]
    fn a_session_view_over_its_budget_is_reported() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join(PREFERENCES)).unwrap();
        for slug in ["a", "b"] {
            fs::write(tmp.path().join(format!("{PREFERENCES}/{slug}.md")), "x").unwrap();
        }
        let vault = Vault::load(tmp.path()).unwrap();
        let whole = context::session_view(&vault, None, &[], usize::MAX)
            .text
            .len();
        let warned = |session_start_max_bytes| {
            let limits = Limits {
                session_start_max_bytes,
                ..limits()
            };
            check(&vault, &limits)
                .iter()
                .any(|i| i.file == PREFERENCES && i.level == Level::Warning)
        };
        assert!(warned(whole - 1));
        assert!(!warned(whole));
    }

    #[test]
    fn a_file_name_that_lost_most_of_its_title_s_words_is_a_warning() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join(PREFERENCES)).unwrap();
        for (slug, heading) in [
            ("book-has-thirteen-chapters", "# Sixteen chapters\n"),
            ("clean-api-over-compat", "# Clean API over compatibility\n"),
            ("no-heading", ""),
        ] {
            fs::write(
                tmp.path().join(format!("{PREFERENCES}/{slug}.md")),
                format!("---\ntype: user\nscope: all repos\nsummary: x\ncreated: 2026-09-01\ntags: [agent-memory]\n---\n{heading}**Why:** x\n"),
            )
            .unwrap();
        }
        let warnings: Vec<String> = check(&Vault::load(tmp.path()).unwrap(), &limits())
            .iter()
            .filter(|i| i.message.starts_with("file name"))
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            warnings,
            [
                "Preferences/book-has-thirteen-chapters.md: warning: file name no longer matches the title: rename it with memory_move to Preferences/sixteen-chapters"
            ]
        );
    }

    #[test]
    fn a_summary_over_the_limit_is_one_warning() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join(PREFERENCES)).unwrap();
        for (slug, length) in [("at-limit", 200), ("over", 201)] {
            fs::write(
                tmp.path().join(format!("{PREFERENCES}/{slug}.md")),
                format!(
                    "---\ntype: user\nscope: all repos\nsummary: {}\ncreated: 2026-09-01\ntags: [agent-memory]\n---\n**Why:** x\n",
                    "é".repeat(length)
                ),
            )
            .unwrap();
        }
        let warnings: Vec<String> = check(&Vault::load(tmp.path()).unwrap(), &limits())
            .iter()
            .filter(|i| i.level == Level::Warning)
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            warnings,
            [
                "Preferences/over.md: warning: summary over 200 characters: one short fact per note, split or shorten it"
            ],
            "counted in characters, not bytes"
        );
    }

    fn index_issues(vault_root: &std::path::Path) -> Vec<String> {
        check(&Vault::load(vault_root).unwrap(), &limits())
            .iter()
            .filter(|i| i.file == INDEX_FILE)
            .map(|i| i.message.clone())
            .collect()
    }

    #[test]
    fn index_must_exist_and_match_the_notes() {
        let tmp = tempfile::tempdir().unwrap();
        let note = tmp.path().join("Preferences/a.md");
        fs::create_dir(note.parent().unwrap()).unwrap();
        fs::write(&note, "---\ntype: user\nscope: all repos\nsummary: old\ncreated: 2026-09-24\ntags: [agent-memory]\n---\n**Why:** test\n").unwrap();
        assert_eq!(index_issues(tmp.path()), ["missing"]);

        let vault = Vault::load(tmp.path()).unwrap();
        fs::write(tmp.path().join(INDEX_FILE), index::generate(&vault)).unwrap();
        assert!(check(&vault, &limits()).is_empty());

        fs::write(
            &note,
            fs::read_to_string(&note).unwrap().replace("old", "new"),
        )
        .unwrap();
        assert_eq!(index_issues(tmp.path()), ["out of date"]);
    }

    #[test]
    fn a_note_s_conflict_copy_is_an_error_other_copies_a_warning() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mark = ".sync-conflict-20261026-101112-ABCDEF7";
        fs::create_dir(root.join(PREFERENCES)).unwrap();
        fs::write(root.join("Preferences/a.md"), "same\nkept\n").unwrap();
        fs::write(
            root.join(format!("Preferences/a{mark}.md")),
            "same\nonly\nhere\n",
        )
        .unwrap();
        fs::write(root.join(format!("Preferences/gone{mark}.md")), "x\n").unwrap();
        fs::write(root.join(format!("{mark}.last-cleanup")), "1\n").unwrap();
        let conflicts: Vec<String> = check(&Vault::load(root).unwrap(), &limits())
            .iter()
            .filter(|i| i.file.contains(mark))
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            conflicts,
            [
                format!(
                    "{mark}.last-cleanup: warning: older sync conflict copy of .last-cleanup: the newer version is in use, memory_delete the copy"
                ),
                format!(
                    "Preferences/a{mark}.md: error: older sync conflict copy of Preferences/a.md (lines only in this copy: 2): merge what is worth keeping into the note with memory_save, then memory_delete the copy"
                ),
                format!(
                    "Preferences/gone{mark}.md: error: sync conflict copy of Preferences/gone.md, which was deleted on another machine: this copy is the only version left, restore it with memory_save or memory_delete it"
                ),
            ]
        );
    }

    #[test]
    fn secrets_are_found_in_the_summary_too() {
        let tmp = tempfile::tempdir().unwrap();
        let note = tmp.path().join("Preferences/a.md");
        fs::create_dir(note.parent().unwrap()).unwrap();
        fs::write(&note, "---\ntype: user\nscope: all repos\nsummary: key AKIAIOSFODNN7EXAMPLE\ncreated: 2026-09-24\ntags: [agent-memory]\n---\n**Why:** test\n").unwrap();
        let issues = check(&Vault::load(tmp.path()).unwrap(), &limits());
        assert!(
            issues
                .iter()
                .any(|i| i.message == "looks like a secret (AWS access key)")
        );
    }

    #[test]
    fn each_near_duplicate_after_the_first_names_it_once() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join(PREFERENCES)).unwrap();
        let note = |summary: &str| {
            format!(
                "---\ntype: user\nscope: all repos\nsummary: {summary}\ncreated: 2026-09-01\ntags: [agent-memory]\n---\n# Commits\n\n**Why:** x\n"
            )
        };
        for (name, summary) in [
            ("a", "commit locally per step, never push"),
            ("b", "commit each step locally, no push"),
            ("c", "commit each step locally"),
            ("d", "the staging database runs on port 5433"),
        ] {
            fs::write(
                tmp.path().join(format!("{PREFERENCES}/{name}.md")),
                note(summary),
            )
            .unwrap();
        }
        let vault = Vault::load(tmp.path()).unwrap();
        let found: Vec<String> = check(&vault, &limits())
            .iter()
            .filter(|i| i.message.starts_with("near-duplicate"))
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            found,
            [
                "Preferences/b.md: warning: near-duplicate of [[Preferences/a]]: merge them if they say the same",
                "Preferences/c.md: warning: near-duplicate of [[Preferences/a]]: merge them if they say the same",
            ]
        );
    }

    fn note(note_type: &str, scope: &str, title: &str, extra: &str) -> String {
        format!(
            "---\ntype: {note_type}\nscope: {scope}\nsummary: {title}\ncreated: 2026-12-20\ntags: [agent-memory]\n{extra}---\n\n# {title}\n\nX.\n\n**Why:** x.\n"
        )
    }

    fn identity(folders: &str) -> String {
        format!("---\ntype: project-identity\nfolders: [{folders}]\n---\n")
    }

    fn findings(files: &[(&str, String)]) -> Vec<String> {
        let tmp = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let file = tmp.path().join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
        let index = index::generate(&Vault::load(tmp.path()).unwrap());
        fs::write(tmp.path().join(INDEX_FILE), index).unwrap();
        check(&Vault::load(tmp.path()).unwrap(), &limits())
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn a_topic_key_that_is_not_a_slug_is_an_error() {
        let found = findings(&[
            (
                &format!("{TOPICS}/homelab/when-two-lines.md"),
                note("reference", "homelab", "When two lines", ""),
            ),
            (
                &format!("{TOPICS}/Bad Topic/when-one-line-block.md"),
                note("reference", "Bad Topic", "When one line block", ""),
            ),
        ]);
        assert_eq!(
            found,
            [format!(
                "{TOPICS}/Bad Topic/when-one-line-block.md: error: topic key `Bad Topic` must be lowercase letters, digits and hyphens"
            )]
        );
    }

    // memory_save names a project after the repo's own folder, which may be no slug at all: such a key is not a finding (#293).
    #[test]
    fn a_project_key_that_is_not_a_slug_is_not_a_finding() {
        assert_eq!(
            findings(&[
                (
                    &format!("{PROJECTS}/My Project/_project.md"),
                    identity("My Project"),
                ),
                (
                    &format!("{PROJECTS}/My Project/deploy-steps.md"),
                    note("project", "My Project", "Deploy steps", ""),
                ),
            ]),
            Vec::<String>::new()
        );
    }

    // The topic decides the scope and every link to the note; it is checked even when the note cannot be parsed.
    #[test]
    fn a_topic_key_is_reported_with_malformed_frontmatter() {
        assert_eq!(
            findings(&[(
                &format!("{TOPICS}/Bad Topic/half-written.md"),
                "# Half written\n\n**Why:** x.\n".to_string(),
            )]),
            [
                format!("{TOPICS}/Bad Topic/half-written.md: error: frontmatter: no frontmatter"),
                format!(
                    "{TOPICS}/Bad Topic/half-written.md: error: topic key `Bad Topic` must be lowercase letters, digits and hyphens"
                ),
            ]
        );
    }

    #[test]
    fn applies_when_is_only_for_preferences_and_one_line() {
        let found = findings(&[
            (&format!("{PROJECTS}/app/_project.md"), identity("app")),
            (
                &format!("{PREFERENCES}/when-ok.md"),
                note(
                    "user",
                    note::ALL_REPOS,
                    "When ok",
                    "applies_when: when both settings files exist\n",
                ),
            ),
            (
                &format!("{PREFERENCES}/when-one-line-block.md"),
                note(
                    "user",
                    note::ALL_REPOS,
                    "When one line block",
                    "applies_when: |\n  when answering a question\n",
                ),
            ),
            (
                &format!("{PREFERENCES}/when-two-lines.md"),
                note(
                    "user",
                    note::ALL_REPOS,
                    "When two lines",
                    "applies_when: |-\n  when cutting a release\n  and when answering questions\n",
                ),
            ),
            (
                &format!("{PROJECTS}/app/deploy-steps.md"),
                note(
                    "project",
                    "app",
                    "Deploy steps",
                    "applies_when: when deploying\n",
                ),
            ),
        ]);
        assert_eq!(
            found,
            [
                format!("{PREFERENCES}/when-two-lines.md: error: applies_when must be one line"),
                format!(
                    "{PROJECTS}/app/deploy-steps.md: error: applies_when is only for preferences (scope `all repos`)"
                ),
            ]
        );
    }

    #[test]
    fn summary_must_be_one_line() {
        let tmp = tempfile::tempdir().unwrap();
        let note = tmp.path().join("Preferences/a.md");
        fs::create_dir(note.parent().unwrap()).unwrap();
        fs::write(&note, "---\ntype: user\nscope: all repos\nsummary: |\n  two\n  lines\ncreated: 2026-09-24\ntags: [agent-memory]\n---\n**Why:** test\n").unwrap();
        let issues = check(&Vault::load(tmp.path()).unwrap(), &limits());
        assert!(
            issues
                .iter()
                .any(|i| i.message == "summary must be one line")
        );
    }
}
