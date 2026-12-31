use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use jiff::Timestamp;

use crate::config::{Config, Limits};
use crate::note::Note;
use crate::vault::{Vault, write_atomic};
use crate::{context, git, lock, usage};

// In the vault (a dot-file the loader and Obsidian skip), synced and committed: a cleanup counts on every machine.
pub const FILE: &str = ".last-cleanup";

// When the last memory cleanup review was read to its end; none before the first.
pub fn last(root: &Path) -> Option<SystemTime> {
    let text = fs::read_to_string(root.join(FILE)).ok()?;
    Some(text.trim().parse::<Timestamp>().ok()?.into())
}

// To the nanosecond, like file times: a note saved in the same second as a cleanup is still before or after it.
pub fn record(config: &Config, at: SystemTime, agent: &str) -> Result<(), String> {
    let root = &config.vault;
    let at = Timestamp::try_from(at).map_err(|e| e.to_string())?;
    let _lock = lock::vault(root)?;
    write_atomic(&root.join(FILE), &format!("{at:.9}\n"))?;
    if config.git_autocommit {
        let paths: Vec<&str> = [Some(FILE), usage::to_commit(root)]
            .into_iter()
            .flatten()
            .collect();
        git::commit(root, &paths, &format!("cleanup: memory reviewed ({agent})"))?;
    }
    Ok(())
}

// Every note before the first cleanup; a note whose file time can't be read counts as changed.
pub fn changed_since(vault: &Vault, since: Option<SystemTime>) -> Vec<&Note> {
    let modified = |note: &Note| {
        fs::metadata(vault.root.join(format!("{}.md", note.path)))
            .and_then(|m| m.modified())
            .ok()
    };
    vault
        .notes
        .iter()
        .filter(|note| since.is_none_or(|since| modified(note).is_none_or(|m| m > since)))
        .collect()
}

// Why a cleanup is due, when it is: this session's memory no longer fits its budget and changed since the last
// cleanup (#124), many notes changed, a long time passed, or a sizeable vault was never cleaned.
pub fn due(
    vault: &Vault,
    limits: &Limits,
    project: Option<&str>,
    now: SystemTime,
) -> Option<String> {
    let max_notes = limits.cleanup_reminder_notes;
    let max_bytes = limits.session_start_max_bytes;
    let last = last(&vault.root);
    let changed = changed_since(vault, last).len();
    let overflows = context::session_view(vault, project, &[], max_bytes)
        .left_out
        .is_some();
    let reason = match last {
        // Not after a cleanup that kept every note: only once memory changed again.
        _ if overflows && changed > 0 => {
            format!("this session's notes overflow its {max_bytes}-byte budget")
        }
        None => (vault.notes.len() > max_notes)
            .then(|| format!("{} notes, never cleaned up", vault.notes.len()))?,
        Some(at) => {
            let days = now.duration_since(at).unwrap_or(Duration::ZERO).as_secs() / 86_400;
            (changed > max_notes || days > limits.cleanup_reminder_days)
                .then(|| format!("{changed} notes changed and {days} days since the last one"))?
        }
    };
    Some(format!(
        "a memory cleanup is due ({reason}): ask to tidy your memory"
    ))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;

    fn vault_of(root: &Path, notes: usize) -> Vault {
        fs::create_dir_all(root.join("Preferences")).unwrap();
        for i in 0..notes {
            fs::write(root.join(format!("Preferences/n-{i}.md")), "x").unwrap();
        }
        Vault::load(root).unwrap()
    }

    #[test]
    fn a_cleanup_is_due_after_many_changes_a_long_time_or_never_in_a_sizeable_vault() {
        let tmp = tempfile::tempdir().unwrap();
        let config = Config {
            git_autocommit: false,
            ..Config::new(tmp.path().to_path_buf())
        };
        let limits = Limits {
            cleanup_reminder_notes: 2,
            cleanup_reminder_days: 30,
            ..config.limits
        };
        let day = Duration::from_secs(86_400);
        let small = vault_of(tmp.path(), 2);
        assert_eq!(
            due(&small, &limits, None, SystemTime::now()),
            None,
            "a small vault never cleaned"
        );
        let vault = vault_of(tmp.path(), 3);
        let now = SystemTime::now();
        assert_eq!(
            due(&vault, &limits, None, now).as_deref(),
            Some("a memory cleanup is due (3 notes, never cleaned up): ask to tidy your memory")
        );

        record(&config, now - 10 * day, "test").unwrap();
        assert_eq!(
            due(&vault, &limits, None, now).as_deref(),
            Some(
                "a memory cleanup is due (3 notes changed and 10 days since the last one): ask to tidy your memory"
            ),
            "every note was written after that cleanup"
        );
        record(&config, now, "test").unwrap();
        assert_eq!(due(&vault, &limits, None, now), None, "just cleaned up");
        assert_eq!(
            due(&vault, &limits, None, now + 31 * day).as_deref(),
            Some(
                "a memory cleanup is due (0 notes changed and 31 days since the last one): ask to tidy your memory"
            )
        );
        assert_eq!(
            due(&vault, &limits, None, now + 30 * day),
            None,
            "30 days is not over 30"
        );
    }

    #[test]
    fn a_cleanup_is_due_once_the_session_overflows_its_budget_and_memory_changed_since_the_last() {
        let tmp = tempfile::tempdir().unwrap();
        let config = Config {
            git_autocommit: false,
            ..Config::new(tmp.path().to_path_buf())
        };
        let limits = Limits {
            session_start_max_bytes: crate::config::MIN_SESSION_START_BYTES,
            ..config.limits
        };
        let now = SystemTime::now();
        // Linux file times can lag the clock by a few milliseconds: the notes must still be newer than the cleanup.
        record(&config, now - Duration::from_secs(60), "test").unwrap();
        let summary = "x".repeat(200);
        for i in 0..30 {
            fs::create_dir_all(tmp.path().join("Preferences")).unwrap();
            fs::write(
                tmp.path().join(format!("Preferences/n-{i}.md")),
                format!("---\ntype: user\nscope: all repos\nsummary: {summary} {i}\n---\nx\n"),
            )
            .unwrap();
        }
        let vault = Vault::load(tmp.path()).unwrap();
        assert_eq!(
            due(&vault, &limits, None, now).as_deref(),
            Some(
                "a memory cleanup is due (this session's notes overflow its 2000-byte budget): ask to tidy your memory"
            )
        );

        record(&config, SystemTime::now() + Duration::from_secs(60), "test").unwrap();
        assert_eq!(
            due(&vault, &limits, None, now),
            None,
            "kept every note at the last cleanup"
        );
    }

    #[test]
    fn none_until_recorded_then_the_recorded_time_to_the_nanosecond_in_a_readable_file() {
        let tmp = tempfile::tempdir().unwrap();
        let config = Config {
            git_autocommit: false,
            ..Config::new(tmp.path().to_path_buf())
        };
        assert_eq!(last(tmp.path()), None);
        // Windows counts system and file times in steps of 100 ns.
        let at = UNIX_EPOCH + Duration::new(1_790_000_000, 123_456_700);
        record(&config, at, "test").unwrap();
        assert_eq!(last(tmp.path()), Some(at));
        assert_eq!(
            fs::read_to_string(tmp.path().join(FILE)).unwrap(),
            "2026-09-21T14:13:20.123456700Z\n"
        );
    }
}
