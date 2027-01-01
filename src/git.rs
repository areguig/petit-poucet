mod command;

use std::fs::File;
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) use command::git_command;

// A git that waits (a hook, a signing prompt) would hold the vault lock for every agent (#231).
pub const TIME_LIMIT: Duration = Duration::from_secs(15);

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let failed = |e: io::Error| format!("git {}: {e}", args.join(" "));
    // Files, not pipes: a process a hook leaves running keeps a pipe open long after git exits.
    let (mut stdout, mut stderr) = (
        tempfile::tempfile().map_err(failed)?,
        tempfile::tempfile().map_err(failed)?,
    );
    let mut child = git_command(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(stdout.try_clone().map_err(failed)?)
        .stderr(stderr.try_clone().map_err(failed)?)
        .spawn()
        .map_err(|e| format!("cannot run git: {e}"))?;
    let status = wait_at_most(&mut child, TIME_LIMIT).map_err(failed)?.ok_or_else(|| {
        format!(
            "git {}: stopped after {} s without finishing; if it left .git/index.lock, remove that file once no git is running",
            args.join(" "),
            TIME_LIMIT.as_secs()
        )
    })?;
    match status.success() {
        true => written(&mut stdout).map_err(failed),
        false => Err(format!(
            "git {}: {}",
            args.join(" "),
            written(&mut stderr).map_err(failed)?.trim()
        )),
    }
}

// What the file holds now: a process a hook left running may still be writing to it.
fn written(file: &mut File) -> io::Result<String> {
    let length = file.metadata()?.len();
    let mut bytes = Vec::new();
    file.rewind()?;
    file.take(length).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

// None once it was stopped at the limit.
fn wait_at_most(child: &mut Child, limit: Duration) -> io::Result<Option<ExitStatus>> {
    let deadline = Instant::now() + limit;
    let mut pause = Duration::from_millis(1);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if Instant::now() >= deadline {
            child.kill()?;
            child.wait()?;
            return Ok(None);
        }
        thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(50));
    }
}

pub fn is_repo(dir: &Path) -> bool {
    git(dir, &["rev-parse", "--git-dir"]).is_ok()
}

pub fn has_identity(dir: &Path) -> bool {
    ["GIT_AUTHOR_IDENT", "GIT_COMMITTER_IDENT"]
        .iter()
        .all(|ident| git(dir, &["-c", "user.useConfigOnly=true", "var", ident]).is_ok())
}

pub fn init(dir: &Path) -> Result<(), String> {
    git(dir, &["init", "--quiet"]).map(drop)
}

// Commits only `paths`: whatever else the user staged stays staged.
pub fn commit(dir: &Path, paths: &[&str], message: &str) -> Result<(), String> {
    let indexed = git(dir, &[&["ls-files", "-z", "--"][..], paths].concat())?;
    let known = on_disk_or_listed(dir, paths, &indexed);
    if known.is_empty() {
        return Ok(());
    }
    git(dir, &[&["add", "--all", "--"][..], &known[..]].concat())?;
    let diff = [
        "diff",
        "--cached",
        "--name-only",
        "--no-renames",
        "-z",
        "--",
    ];
    let staged = git(dir, &[&diff[..], &known[..]].concat())?;
    if staged.is_empty() {
        return Ok(());
    }
    let changed = on_disk_or_listed(dir, &known, &staged);
    let before = head(dir);
    let committed = git(
        dir,
        &[
            &["commit", "--quiet", "-m", message, "--"][..],
            &changed[..],
        ]
        .concat(),
    );
    // git runs post-commit once the commit is made: stopped or failing there, it reports a commit that HEAD holds.
    match committed {
        Err(_)
            if head(dir)
                .is_some_and(|after| Some(&after) != before.as_ref() && after.1 == message) =>
        {
            Ok(())
        }
        committed => committed.map(drop),
    }
}

// HEAD's commit id and message; none before the first commit.
fn head(dir: &Path) -> Option<(String, String)> {
    let out = git(dir, &["log", "-1", "--format=%H%x00%B"]).ok()?;
    let (id, message) = out.split_once('\0')?;
    Some((id.to_string(), message.trim_end().to_string()))
}

// git refuses a pathspec matching nothing, as a removed file it never committed.
fn on_disk_or_listed<'a>(dir: &Path, paths: &[&'a str], listed: &str) -> Vec<&'a str> {
    let listed: Vec<&str> = listed.split_terminator('\0').collect();
    paths
        .iter()
        .copied()
        .filter(|path| dir.join(path).exists() || listed.contains(path))
        .collect()
}

// Files with uncommitted changes. Takes no git lock, so it never collides with a commit running beside it.
pub fn changed(dir: &Path) -> Result<Vec<String>, String> {
    let out = git(
        dir,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=all",
        ],
    )?;
    Ok(out
        .split('\0')
        .filter_map(|entry| entry.get(3..))
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect())
}

// Tracked files and the untracked ones git doesn't ignore, from `dir` down; none when it is no repository.
pub fn files(dir: &Path) -> Vec<String> {
    git(
        dir,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )
    .map(|out| out.split_terminator('\0').map(str::to_string).collect())
    .unwrap_or_default()
}

// The git folder a checkout shares with its worktrees, resolved.
pub fn common_dir(dir: &Path) -> Option<PathBuf> {
    let out = git(dir, &["rev-parse", "--git-common-dir"]).ok()?;
    dunce::canonicalize(dir.join(out.trim_end())).ok()
}

pub fn toplevel(dir: &Path) -> Option<String> {
    git(dir, &["rev-parse", "--show-toplevel"])
        .ok()
        .map(|s| s.trim().to_string())
}

pub fn remote_urls(dir: &Path) -> Vec<String> {
    let Ok(out) = git(dir, &["remote", "-v"]) else {
        return Vec::new();
    };
    let mut urls: Vec<String> = out
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1))
        .map(str::to_string)
        .collect();
    urls.dedup();
    urls
}

#[cfg(test)]
pub fn set_test_identity(dir: &Path) {
    git(dir, &["config", "--local", "user.name", "test"]).unwrap();
    git(
        dir,
        &["config", "--local", "user.email", "test@example.com"],
    )
    .unwrap();
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn a_removed_file_git_never_committed_adds_nothing_to_the_commit() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        init(dir).unwrap();
        set_test_identity(dir);
        fs::write(dir.join("kept.md"), "kept").unwrap();
        fs::write(dir.join("staged.md"), "staged").unwrap();
        git(dir, &["add", "staged.md"]).unwrap();
        fs::remove_file(dir.join("staged.md")).unwrap();

        commit(dir, &["kept.md", "untracked.md", "staged.md"], "first").unwrap();
        commit(dir, &["untracked.md", "staged.md"], "second").unwrap();
        assert_eq!(git(dir, &["log", "--format=%s"]).unwrap(), "first\n");
        assert_eq!(git(dir, &["ls-files"]).unwrap(), "kept.md\n");
        assert_eq!(changed(dir).unwrap(), Vec::<String>::new());
    }
}
