use std::path::Path;

use crate::vault::Vault;
use crate::{checkouts, git, hook_command};

// For the reply of a save that creates project `new` from `dir`: a renamed repo looks like a new one.
pub fn notice(vault: &Vault, dir: &Path, new: &str) -> Option<String> {
    let old = previous_project(vault, dir)?;
    let run =
        merge_command(&old, new).map_or(String::new(), |command| format!(", then run `{command}`"));
    Some(format!(
        "this checkout was project `{old}`; if the repo was renamed, ask the user{run}"
    ))
}

// None when no command can be written that every shell reads as meant.
fn merge_command(old: &str, new: &str) -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let words = [
        program_word(&exe)?,
        "merge-project".to_string(),
        shell_word(old)?,
        shell_word(new)?,
    ];
    Some(words.join(" "))
}

// The project this machine last saw in the same repository, worktrees included.
fn previous_project(vault: &Vault, dir: &Path) -> Option<String> {
    let repository = git::common_dir(dir)?;
    checkouts::load(&vault.root)
        .into_iter()
        .filter(|(key, _)| vault.projects.iter().any(|p| p.key == *key))
        .find(|(_, checkout)| git::common_dir(checkout).as_ref() == Some(&repository))
        .map(|(key, _)| key)
}

// Windows agents type into cmd, PowerShell or Git Bash: forward slashes and no quotes work in all three.
fn program_word(exe: &Path) -> Option<String> {
    match cfg!(windows) {
        true => windows_word(&hook_command::windows_path(exe).replace('\\', "/")),
        false => shell_word(&exe.to_string_lossy()),
    }
}

fn shell_word(word: &str) -> Option<String> {
    match cfg!(windows) {
        true => windows_word(word),
        false => Some(
            shlex::try_quote(word)
                .expect("paths and project keys have no NUL")
                .into_owned(),
        ),
    }
}

// Inside double quotes PowerShell and Git Bash still expand `$` and the backtick.
fn windows_word(word: &str) -> Option<String> {
    if word.contains(['$', '`']) {
        return None;
    }
    let plain = |c: char| c.is_alphanumeric() || "-_./:~".contains(c);
    match word.chars().all(plain) {
        true => Some(word.to_string()),
        false => Some(format!("\"{word}\"")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windows_word_that_a_shell_would_expand_in_quotes_is_not_written() {
        assert_eq!(windows_word("me-tool").as_deref(), Some("me-tool"));
        assert_eq!(windows_word("my app").as_deref(), Some("\"my app\""));
        assert_eq!(windows_word("my$app"), None);
        assert_eq!(windows_word("my`app"), None);
    }

    #[test]
    fn a_word_is_quoted_only_when_the_shell_needs_it() {
        assert_eq!(shell_word("me-tool").as_deref(), Some("me-tool"));
        let quoted = if cfg!(windows) {
            "\"my app\""
        } else {
            "'my app'"
        };
        assert_eq!(shell_word("my app").as_deref(), Some(quoted));
    }
}
