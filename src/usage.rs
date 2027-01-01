use std::collections::BTreeMap;
use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::BuildHasher;
use std::path::{Path, PathBuf};

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use crate::vault::write_atomic;
use crate::{state, sync_conflict};

// In the vault, synced and committed with the notes; one file per machine, so two machines never write the same one.
pub const DIR: &str = ".usage";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub reads: u32,
    pub last_read: Date,
}

// What one machine saw, or the sum over every machine.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    #[serde(default)]
    pub notes: BTreeMap<String, Usage>,
    // Last day a session loaded each project.
    #[serde(default)]
    pub projects: BTreeMap<String, Date>,
    // The first day counted: a note can only be called unused once its whole period was counted.
    #[serde(default)]
    pub since: Option<Date>,
}

impl Activity {
    fn add_note(&mut self, path: String, usage: Usage) {
        self.notes
            .entry(path)
            .and_modify(|u| {
                u.reads += usage.reads;
                u.last_read = u.last_read.max(usage.last_read);
            })
            .or_insert(usage);
    }

    fn add(&mut self, other: Activity) {
        for (path, usage) in other.notes {
            self.add_note(path, usage);
        }
        for (project, day) in other.projects {
            let last = self.projects.entry(project).or_insert(day);
            *last = (*last).max(day);
        }
        self.since = match (self.since, other.since) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }
}

// None before the first count; an unreadable or damaged file is an error, so no write replaces its counts.
fn read(file: &Path) -> Result<Activity, String> {
    match fs::read_to_string(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Activity::default()),
        Err(e) => Err(format!("{}: {e}", file.display())),
        Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display())),
    }
}

fn write(file: &Path, activity: &Activity) -> Result<(), String> {
    fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(activity).map_err(|e| e.to_string())?;
    write_atomic(file, &text)
}

// Created once per machine and kept out of the vault, so each machine has its own usage file.
fn machine_id(root: &Path) -> Result<String, String> {
    let file = state::dir(root)?.join("machine-id");
    if let Ok(id) = fs::read_to_string(&file) {
        return Ok(id.trim().to_string());
    }
    let id = format!("{:016x}", RandomState::new().hash_one(std::process::id()));
    write_atomic(&file, &id)?;
    Ok(id)
}

// This machine's file; the usage kept in `.petit-poucet/` before 0.4 becomes it the first time.
fn own_file(root: &Path) -> Result<PathBuf, String> {
    let file = root.join(DIR).join(format!("{}.json", machine_id(root)?));
    let old = root.join(state::DIR).join("usage.json");
    if !file.exists() && old.exists() {
        // Unreadable, the old file stays: an error, not empty counts that would replace it.
        let text = fs::read_to_string(&old).map_err(|e| format!("{}: {e}", old.display()))?;
        let notes: BTreeMap<String, Usage> =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", old.display()))?;
        write(
            &file,
            &Activity {
                notes,
                ..Activity::default()
            },
        )?;
        fs::remove_file(&old).map_err(|e| e.to_string())?;
    }
    Ok(file)
}

// A Syncthing conflict copy holds counts its machine's own file already has: it is left alone, uncounted.
pub fn machine_files(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root.join(DIR)) else {
        return Vec::new();
    };
    entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter(|p| sync_conflict::original_of(&p.file_name().unwrap().to_string_lossy()).is_none())
        .collect()
}

// The sum over every machine: reads added up for the notes that exist, the latest days kept.
pub fn load(root: &Path) -> Activity {
    // Migrates first, so usage kept before 0.4 counts from the start.
    let _ = own_file(root);
    let machines: Vec<Activity> = machine_files(root)
        .iter()
        .filter_map(|f| read(f).ok())
        .collect();
    let exists = |path: &str| root.join(format!("{path}.md")).is_file();
    let mut total = Activity::default();
    for mut machine in machines {
        for (path, usage) in std::mem::take(&mut machine.notes) {
            if exists(&path) {
                total.add_note(path, usage);
            }
        }
        total.add(machine);
    }
    total
}

// What a commit that happens anyway stages for usage; a read never makes a commit of its own.
pub fn to_commit(root: &Path) -> Option<&'static str> {
    root.join(DIR).exists().then_some(DIR)
}

fn update(root: &Path, today: Date, change: impl FnOnce(&mut Activity)) -> Result<(), String> {
    let file = own_file(root)?;
    let mut activity = read(&file)?;
    activity.since.get_or_insert(today);
    change(&mut activity);
    write(&file, &activity)
}

pub fn record_read(root: &Path, path: &str, today: Date) -> Result<(), String> {
    update(root, today, |activity| {
        let entry = activity.notes.entry(path.to_string()).or_insert(Usage {
            reads: 0,
            last_read: today,
        });
        entry.reads += 1;
        entry.last_read = today;
    })
}

pub fn record_session(root: &Path, project: &str, today: Date) -> Result<(), String> {
    update(root, today, |activity| {
        activity.projects.insert(project.to_string(), today);
    })
}

// Moves or drops this machine's counts for a note. Other machines' counts of a moved note restart: their files are
// theirs to write (#234), and following moves across machines can't be done reliably.
pub fn relocate(root: &Path, old: &str, new: Option<&str>) -> Result<(), String> {
    let file = own_file(root)?;
    let mut activity = read(&file)?;
    let entry = activity.notes.remove(old);
    if let Some(new) = new {
        // Counts already at `new` are a deleted note's, whose deletion reached here through sync.
        activity.notes.remove(new);
        if let Some(entry) = entry {
            activity.notes.insert(new.to_string(), entry);
        }
    }
    write(&file, &activity)
}

// Moves this machine's counts of several notes in one write. A path without a count is left alone, so that
// running this again loses nothing.
pub fn relocate_all(root: &Path, moves: &[(String, String)]) -> Result<(), String> {
    let file = own_file(root)?;
    let mut activity = read(&file)?;
    let mut changed = false;
    for (old, new) in moves {
        if let Some(entry) = activity.notes.remove(old) {
            activity.notes.insert(new.clone(), entry);
            changed = true;
        }
    }
    match changed {
        true => write(&file, &activity),
        false => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(d: i8) -> Date {
        jiff::civil::date(2026, 9, d)
    }

    // Counts are kept only for notes that exist; moving one here stands for memory_move.
    fn note(root: &Path, path: &str) {
        let file = root.join(format!("{path}.md"));
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "").unwrap();
    }

    fn move_note(root: &Path, old: &str, new: &str) {
        note(root, new);
        fs::remove_file(root.join(format!("{old}.md"))).unwrap();
        relocate(root, old, Some(new)).unwrap();
    }

    #[test]
    fn counts_reads_and_sessions_and_follows_moves_and_deletes() {
        let tmp = tempfile::tempdir().unwrap();
        note(tmp.path(), "Preferences/a");
        note(tmp.path(), "Preferences/b");
        record_read(tmp.path(), "Preferences/a", day(1)).unwrap();
        record_read(tmp.path(), "Preferences/a", day(24)).unwrap();
        record_read(tmp.path(), "Preferences/b", day(1)).unwrap();
        record_session(tmp.path(), "app", day(2)).unwrap();
        let activity = load(tmp.path());
        assert_eq!(
            activity.notes["Preferences/a"],
            Usage {
                reads: 2,
                last_read: day(24)
            }
        );
        assert_eq!(activity.projects["app"], day(2));
        assert_eq!(
            activity.since,
            Some(day(1)),
            "set by the first count, kept after"
        );

        move_note(tmp.path(), "Preferences/a", "Projects/p/a");
        fs::remove_file(tmp.path().join("Preferences/b.md")).unwrap();
        relocate(tmp.path(), "Preferences/b", None).unwrap();
        relocate(tmp.path(), "Preferences/never-read", None).unwrap();
        let notes = load(tmp.path()).notes;
        assert_eq!(notes.keys().collect::<Vec<_>>(), ["Projects/p/a"]);
        assert_eq!(notes["Projects/p/a"].reads, 2);
    }

    #[test]
    fn every_machine_counts_and_a_move_writes_only_this_machine_s_file() {
        let tmp = tempfile::tempdir().unwrap();
        note(tmp.path(), "Preferences/a");
        record_read(tmp.path(), "Preferences/a", day(3)).unwrap();
        record_session(tmp.path(), "app", day(3)).unwrap();
        let other = Activity {
            notes: BTreeMap::from([(
                "Preferences/a".to_string(),
                Usage {
                    reads: 4,
                    last_read: day(9),
                },
            )]),
            projects: BTreeMap::from([("app".to_string(), day(1))]),
            since: Some(day(1)),
        };
        let other_file = tmp.path().join(DIR).join("other.json");
        write(&other_file, &other).unwrap();

        let total = load(tmp.path());
        assert_eq!(
            total.notes["Preferences/a"],
            Usage {
                reads: 5,
                last_read: day(9)
            }
        );
        assert_eq!(total.projects["app"], day(3), "the latest day wins");
        assert_eq!(total.since, Some(day(1)), "the first day counted anywhere");

        let other_bytes = fs::read(&other_file).unwrap();
        move_note(tmp.path(), "Preferences/a", "Topics/t/a");
        assert_eq!(fs::read(&other_file).unwrap(), other_bytes);
        let total = load(tmp.path());
        assert_eq!(total.notes.keys().collect::<Vec<_>>(), ["Topics/t/a"]);
        assert_eq!(
            total.notes["Topics/t/a"].reads, 1,
            "this machine's reads follow, the other's restart"
        );
    }

    // b is deleted on another machine and synced here, leaving this machine's reads of it; then a moves to b.
    #[test]
    fn a_move_into_the_path_of_a_note_deleted_elsewhere_drops_that_note_s_reads() {
        let tmp = tempfile::tempdir().unwrap();
        for path in ["Preferences/a", "Preferences/b"] {
            note(tmp.path(), path);
        }
        record_read(tmp.path(), "Preferences/b", day(9)).unwrap();
        record_read(tmp.path(), "Preferences/b", day(9)).unwrap();
        fs::remove_file(tmp.path().join("Preferences/b.md")).unwrap();
        move_note(tmp.path(), "Preferences/a", "Preferences/b");
        assert_eq!(load(tmp.path()).notes, BTreeMap::new(), "a was never read");

        record_read(tmp.path(), "Preferences/b", day(3)).unwrap();
        fs::remove_file(tmp.path().join("Preferences/b.md")).unwrap();
        note(tmp.path(), "Preferences/a");
        record_read(tmp.path(), "Preferences/a", day(1)).unwrap();
        move_note(tmp.path(), "Preferences/a", "Preferences/b");
        assert_eq!(
            load(tmp.path()).notes["Preferences/b"],
            Usage {
                reads: 1,
                last_read: day(1)
            },
            "a's own read only"
        );
    }

    // Another machine's file, with one read of `read`.
    fn machine(root: &Path, name: &str, read: &str) {
        let activity = Activity {
            notes: BTreeMap::from([(
                read.to_string(),
                Usage {
                    reads: 1,
                    last_read: day(1),
                },
            )]),
            ..Activity::default()
        };
        write(&root.join(DIR).join(format!("{name}.json")), &activity).unwrap();
    }

    // Here a is moved to b and a new note saved at a; another machine reads only the new one, which is then deleted.
    #[test]
    fn reads_of_a_deleted_note_go_nowhere_even_where_a_moved_note_was() {
        let tmp = tempfile::tempdir().unwrap();
        note(tmp.path(), "Preferences/a");
        record_read(tmp.path(), "Preferences/a", day(1)).unwrap();
        move_note(tmp.path(), "Preferences/a", "Preferences/b");
        note(tmp.path(), "Preferences/a");
        machine(tmp.path(), "other", "Preferences/a");
        fs::remove_file(tmp.path().join("Preferences/a.md")).unwrap();
        relocate(tmp.path(), "Preferences/a", None).unwrap();
        let notes = load(tmp.path()).notes;
        assert_eq!(notes.keys().collect::<Vec<_>>(), ["Preferences/b"]);
        assert_eq!(
            notes["Preferences/b"].reads, 1,
            "only this machine's read of the moved note"
        );
    }

    // Accepted: telling the two notes apart would need a date on every read. The counts only keep a note off the
    // unused list for a while.
    #[test]
    fn a_note_saved_where_a_deleted_one_was_gets_the_other_machines_reads_of_it() {
        let tmp = tempfile::tempdir().unwrap();
        machine(tmp.path(), "other", "Preferences/a");
        note(tmp.path(), "Preferences/a");
        record_read(tmp.path(), "Preferences/a", day(2)).unwrap();
        fs::remove_file(tmp.path().join("Preferences/a.md")).unwrap();
        relocate(tmp.path(), "Preferences/a", None).unwrap();
        assert_eq!(load(tmp.path()).notes, BTreeMap::new(), "deleted");
        note(tmp.path(), "Preferences/a");
        assert_eq!(
            load(tmp.path()).notes["Preferences/a"].reads,
            1,
            "the other machine's read only"
        );
    }

    #[test]
    fn a_syncthing_conflict_copy_is_not_another_machine() {
        let tmp = tempfile::tempdir().unwrap();
        let usage = |reads, d| Activity {
            notes: BTreeMap::from([(
                "Preferences/a".to_string(),
                Usage {
                    reads,
                    last_read: day(d),
                },
            )]),
            projects: BTreeMap::from([("app".to_string(), day(d))]),
            since: Some(day(d)),
        };
        note(tmp.path(), "Preferences/a");
        let dir = tmp.path().join(DIR);
        write(&dir.join("machine.json"), &usage(5, 10)).unwrap();
        write(&dir.join("other.json"), &usage(2, 12)).unwrap();
        let copy = dir.join("machine.sync-conflict-20261026-101112-ABCDEF7.json");
        write(&copy, &usage(4, 20)).unwrap();
        write(
            &dir.join("early.sync-conflict-20261026-101112-ABCDEF7.json"),
            &usage(1, 1),
        )
        .unwrap();
        let bytes = fs::read(&copy).unwrap();

        let total = load(tmp.path());
        assert_eq!(
            total.notes["Preferences/a"],
            Usage {
                reads: 7,
                last_read: day(12)
            }
        );
        assert_eq!(total.projects["app"], day(12));
        assert_eq!(total.since, Some(day(10)));

        move_note(tmp.path(), "Preferences/a", "Topics/t/a");
        assert_eq!(
            load(tmp.path()).notes,
            BTreeMap::new(),
            "the other machines' counts restart"
        );
        assert_eq!(
            fs::read(&copy).unwrap(),
            bytes,
            "the copy is left as synced"
        );
    }

    #[test]
    fn the_machine_id_is_made_once() {
        let tmp = tempfile::tempdir().unwrap();
        let id = machine_id(tmp.path()).unwrap();
        assert_eq!(id.len(), 16);
        assert_eq!(machine_id(tmp.path()).unwrap(), id);
    }

    #[test]
    fn usage_kept_before_0_4_moves_into_the_vault_once() {
        let tmp = tempfile::tempdir().unwrap();
        note(tmp.path(), "Preferences/a");
        let old = state::dir(tmp.path()).unwrap().join("usage.json");
        fs::write(
            &old,
            r#"{"Preferences/a": {"reads": 3, "last_read": "2026-09-20"}}"#,
        )
        .unwrap();

        assert_eq!(load(tmp.path()).notes["Preferences/a"].reads, 3);
        assert!(!old.exists());
        record_read(tmp.path(), "Preferences/a", day(21)).unwrap();
        assert_eq!(load(tmp.path()).notes["Preferences/a"].reads, 4);
    }

    #[test]
    fn a_damaged_usage_file_from_before_0_4_stays_and_a_move_fails() {
        let tmp = tempfile::tempdir().unwrap();
        note(tmp.path(), "Preferences/a");
        let old = state::dir(tmp.path()).unwrap().join("usage.json");
        let damaged = br#"{"Preferences/a": {"reads": 3"#;
        fs::write(&old, damaged).unwrap();

        assert!(relocate(tmp.path(), "Preferences/a", Some("Preferences/b")).is_err());
        assert_eq!(fs::read(&old).unwrap(), damaged);
        assert!(
            machine_files(tmp.path()).is_empty(),
            "no usage file written"
        );
    }

    #[test]
    fn missing_or_broken_files_mean_no_usage_yet() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(load(tmp.path()), Activity::default());
        fs::create_dir_all(tmp.path().join(DIR)).unwrap();
        fs::write(tmp.path().join(DIR).join("broken.json"), "not json").unwrap();
        assert_eq!(load(tmp.path()), Activity::default());
    }
}
