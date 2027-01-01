use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use regex::Regex;

use crate::config::Config;
use crate::init::{self, STIGNORE};
use crate::note::{self, Note};
use crate::project::{self, IDENTITY_FILE, Identity};
use crate::vault::{PREFERENCES, PROJECTS, TOPICS, Vault, write_atomic};
use crate::{change, lock, usage};

// Finder's own file: it holds nothing of the user's and goes with the folder.
const FINDER_FILE: &str = ".DS_Store";

// What passed every check: the file names still to move, and both identities.
struct Checked {
    notes: Vec<String>,
    from_identity: Option<String>,
    into_identity: String,
}

// The files to write before anything moves.
struct Edits {
    identity: Option<String>,
    rescoped: Vec<(String, String)>,
}

// Every step is safe to repeat: running the same merge again finishes one that left notes in `from`.
pub fn merge_project(config: &Config, from: &str, into: &str) -> Result<String, String> {
    let root = &config.vault;
    if !root.is_dir() {
        return Err(format!("vault not found: {}", root.display()));
    }
    let _lock = lock::vault(root)?;
    let vault = Vault::load(root)?;
    let (old, new) = (format!("{PROJECTS}/{from}"), format!("{PROJECTS}/{into}"));
    let checked = check(&vault, from, into)?;
    let edits = prepare(&vault, &checked, &old, into)?;
    // Before the files: an interrupted merge run again no longer lists the notes already moved.
    let usage_warning = usage::relocate_all(root, &note_moves(&checked.notes, &old, &new))
        .err()
        .map(|e| format!("warning: usage counts not moved: {e}"));
    let rewritten = move_notes(&vault, &checked.notes, &edits, &old, &new)?;
    remove_folder(&root.join(&old)).map_err(|e| format!("{old}: {e}"))?;
    // All of the vault, as `sync::catch_up` does: it takes in what an interrupted run left.
    let changed = vec![".".to_string()];
    let (_, commit_warning) = change::finish(config, changed, &format!("merge: {old} -> {new}"))?;
    let warnings = usage_warning.into_iter().chain(commit_warning);
    Ok(report(&checked.notes, &rewritten, &old, &new, warnings))
}

// Writes nothing: a refused merge leaves the vault as it was.
fn check(vault: &Vault, from: &str, into: &str) -> Result<Checked, String> {
    let root = &vault.root;
    // One folder on macOS and Windows.
    if from.to_lowercase() == into.to_lowercase() {
        return Err(format!("`{from}` and `{into}` are the same project"));
    }
    let known = |key: &str| vault.projects.iter().any(|p| p.key == key);
    let unknown = |key: &str| Err(format!("unknown project `{key}`"));
    if !known(into) {
        return unknown(into);
    }
    if !known(from) {
        return unknown(from);
    }
    let into_identity = identity_text(root, into)?.ok_or(format!(
        "{PROJECTS}/{into}/{IDENTITY_FILE} is missing: merge into a project that has one"
    ))?;
    let from_identity = identity_text(root, from)?;
    check_conflicts(vault, from, into)?;
    check_stignore(root, from, into)?;
    let notes = notes_of(root, from)?;
    check_collisions(root, &notes, into)?;
    Ok(Checked {
        notes,
        from_identity,
        into_identity,
    })
}

// None when the project has no identity file.
fn identity_text(root: &Path, key: &str) -> Result<Option<String>, String> {
    let file = format!("{PROJECTS}/{key}/{IDENTITY_FILE}");
    let invalid = |e: String| format!("{file} is invalid ({e}): fix it first");
    match fs::read_to_string(root.join(&file)) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(invalid(e.to_string())),
        Ok(text) => {
            Identity::parse(&text).map_err(invalid)?;
            Ok(Some(text))
        }
    }
}

fn check_conflicts(vault: &Vault, from: &str, into: &str) -> Result<(), String> {
    let folders = [from, into].map(|key| format!("{PROJECTS}/{key}/"));
    let copies: Vec<&str> = vault
        .conflicts
        .iter()
        .map(|c| c.copy.as_str())
        .filter(|copy| folders.iter().any(|folder| copy.starts_with(folder)))
        .collect();
    match copies.is_empty() {
        true => Ok(()),
        false => Err(format!(
            "merge these sync conflict copies first: {}",
            copies.join(", ")
        )),
    }
}

// This machine's `.stignore` is by path: moved notes would start syncing, or stop.
fn check_stignore(root: &Path, from: &str, into: &str) -> Result<(), String> {
    let lines: Vec<String> = init::own_ignore_lines(root)
        .into_iter()
        .filter(|line| [from, into].iter().any(|key| may_cover(line, key)))
        .chain(init::included_ignore_files(root))
        .collect();
    match lines.is_empty() {
        true => Ok(()),
        false => Err(format!(
            "this machine's {STIGNORE} may cover one of these projects, remove or change these lines first: {}",
            lines.join(", ")
        )),
    }
}

// Errs on the side of refusing: a line that may cover the project would stop or start covering its moved notes.
fn may_cover(line: &str, key: &str) -> bool {
    let mut pattern = line;
    // Syncthing's prefixes, such as `(?d)` and `(?i)`.
    while let Some((_, rest)) = pattern.strip_prefix("(?").and_then(|p| p.split_once(')')) {
        pattern = rest;
    }
    let segments: Vec<&str> = pattern.split('/').collect();
    let is = |segment: &str, folder: &str| segment.eq_ignore_ascii_case(folder);
    if matches!(segments[..], ["", root, _, ..] if is(root, TOPICS) || is(root, PREFERENCES)) {
        return false;
    }
    // Braces and brackets are not interpreted.
    if pattern.contains(['{', '[']) {
        return true;
    }
    // Wildcards alone cover everything; beside a name, only the name tells what the line covers.
    let mut names = segments
        .iter()
        .filter(|s| !["", "*", "**"].contains(s) && !is(s, PROJECTS))
        .peekable();
    names.peek().is_none() || names.any(|name| glob_matches(name, key))
}

fn glob_matches(glob: &str, name: &str) -> bool {
    let pattern = regex::escape(glob).replace(r"\*", ".*").replace(r"\?", ".");
    Regex::new(&format!("(?i)^{pattern}$")).is_ok_and(|regex| regex.is_match(name))
}

// The notes to move: anything else in the folder would be left behind or lost.
fn notes_of(root: &Path, key: &str) -> Result<Vec<String>, String> {
    let folder = format!("{PROJECTS}/{key}");
    let failed = |e: std::io::Error| format!("{folder}: {e}");
    let entries = match fs::read_dir(root.join(&folder)) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries.map_err(failed)?,
    };
    let (mut notes, mut others) = (Vec::new(), Vec::new());
    for entry in entries {
        let entry = entry.map_err(failed)?;
        let is_file = entry.file_type().map_err(failed)?.is_file();
        match entry.file_name().into_string() {
            Ok(name) if is_file && [IDENTITY_FILE, FINDER_FILE].contains(&name.as_str()) => {}
            Ok(name) if is_file && !name.starts_with('.') && name.ends_with(".md") => {
                notes.push(name)
            }
            Ok(name) => others.push(name),
            Err(name) => others.push(name.to_string_lossy().into_owned()),
        }
    }
    notes.sort();
    others.sort();
    match others.is_empty() {
        true => Ok(notes),
        false => Err(format!(
            "{folder} holds files that are not a note, move or delete them first: {}",
            others.join(", ")
        )),
    }
}

// Names that differ only by case are one file on macOS and Windows.
fn check_collisions(root: &Path, notes: &[String], into: &str) -> Result<(), String> {
    let folder = format!("{PROJECTS}/{into}");
    let taken: HashSet<String> = fs::read_dir(root.join(&folder))
        .and_then(|entries| {
            entries
                .map(|e| Ok(e?.file_name().to_string_lossy().to_lowercase()))
                .collect()
        })
        .map_err(|e| format!("{folder}: {e}"))?;
    let both: Vec<&str> = notes
        .iter()
        .filter(|name| taken.contains(&name.to_lowercase()))
        .map(String::as_str)
        .collect();
    match both.is_empty() {
        true => Ok(()),
        false => Err(format!(
            "both projects have: {}; merge or rename one of each first",
            both.join(", ")
        )),
    }
}

fn prepare(vault: &Vault, checked: &Checked, old: &str, into: &str) -> Result<Edits, String> {
    let identity = checked
        .from_identity
        .as_ref()
        .map(|from| project::merge_identities(&checked.into_identity, from))
        .transpose()?;
    let mut rescoped = Vec::new();
    for note in vault.notes.iter().filter(|n| is_under(&n.path, old)) {
        if let Some(text) = rescope(note, into)? {
            rescoped.push((format!("{}.md", note.path), text));
        }
    }
    Ok(Edits { identity, rescoped })
}

fn is_under(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.starts_with('/'))
}

// `updated` stays: the note's fact did not change. An unreadable note moves as it is.
fn rescope(note: &Note, scope: &str) -> Result<Option<String>, String> {
    match &note.frontmatter {
        Ok(frontmatter) if frontmatter.scope != scope => {
            let mut frontmatter = frontmatter.clone();
            frontmatter.scope = scope.to_string();
            note::render(&frontmatter, &note.body).map(Some)
        }
        _ => Ok(None),
    }
}

// Each note's path before and after.
fn note_moves(notes: &[String], old: &str, new: &str) -> Vec<(String, String)> {
    notes
        .iter()
        .map(|file| file.strip_suffix(".md").unwrap_or(file))
        .map(|name| (format!("{old}/{name}"), format!("{new}/{name}")))
        .collect()
}

// Writes the edits, then moves; returns the files whose links changed.
fn move_notes(
    vault: &Vault,
    notes: &[String],
    edits: &Edits,
    old: &str,
    new: &str,
) -> Result<Vec<String>, String> {
    let root = &vault.root;
    if let Some(identity) = &edits.identity {
        write_atomic(&root.join(new).join(IDENTITY_FILE), identity)?;
    }
    for (file, text) in &edits.rescoped {
        write_atomic(&root.join(file), text)?;
    }
    let relink = |body: &str| {
        note::map_links(body, |target| {
            is_under(target, old).then(|| target.replacen(old, new, 1))
        })
    };
    let rewritten =
        change::rewrite_links(root, &vault.notes, |target| is_under(target, old), relink)?;
    for name in notes {
        move_file(root, &format!("{old}/{name}"), &format!("{new}/{name}"))?;
    }
    Ok(rewritten)
}

// `rename` replaces what is there: a file synced in since the checks must not be lost.
fn move_file(root: &Path, old: &str, new: &str) -> Result<(), String> {
    if root.join(new).symlink_metadata().is_ok() {
        return Err(format!("{new} already exists: {old} was not moved"));
    }
    fs::rename(root.join(old), root.join(new)).map_err(|e| format!("{old}: {e}"))
}

// File by file, never recursively: anything unexpected keeps the folder and fails.
fn remove_folder(folder: &Path) -> std::io::Result<()> {
    for file in [IDENTITY_FILE, FINDER_FILE] {
        match fs::remove_file(folder.join(file)) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    match fs::remove_dir(folder) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn report(
    notes: &[String],
    rewritten: &[String],
    old: &str,
    new: &str,
    warnings: impl Iterator<Item = String>,
) -> String {
    let moved: Vec<String> = notes.iter().map(|name| format!("{new}/{name}")).collect();
    let noun = if moved.len() == 1 { "note" } else { "notes" };
    let mut summary = format!("moved {} {noun} from {old} to {new}", moved.len());
    if !moved.is_empty() {
        summary = format!("{summary}: {}", change::list(&moved));
    }
    let mut lines = vec![summary];
    // A rewritten note of the merged project is at its new path by now.
    let mut relinked: Vec<String> = rewritten
        .iter()
        .map(|file| match is_under(file, old) {
            true => file.replacen(old, new, 1),
            false => file.clone(),
        })
        .collect();
    relinked.sort();
    if !relinked.is_empty() {
        lines.push(format!("links rewritten in: {}", change::list(&relinked)));
    }
    lines.extend(warnings);
    lines.join("\n")
}
