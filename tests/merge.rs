mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use common::{
    Client, command_for, copy_dir, git_command, git_log, git_status, petit_poucet, session_start,
    start, stdout,
};
use serde_json::{Value, json};
use tempfile::TempDir;

const MERGE_COMMIT: &str = "merge: Projects/old -> Projects/new";

fn git(dir: &Path, args: &[&str]) -> String {
    let output = git_command(dir)
        .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    stdout(&output)
}

fn write(vault: &Path, path: &str, text: &str) {
    let file = vault.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

fn read(vault: &Path, path: &str) -> String {
    fs::read_to_string(vault.join(path)).unwrap()
}

fn note(scope: &str, summary: &str, body: &str) -> String {
    format!(
        "---\ntype: reference\nscope: {scope}\nsummary: {summary}\ncreated: 2026-09-01\nupdated: 2026-09-02\ntags: [agent-memory]\n---\n\n# {summary}\n\n{body}\n\n**Why:** a test.\n"
    )
}

fn identity(remote: &str, folder: &str) -> String {
    format!("---\ntype: project-identity\nremotes: [{remote}]\nfolders: [{folder}]\n---\n")
}

// Every file the merge may touch, by its '/' path: git's and petit-poucet's own state are left out.
fn snapshot(vault: &Path) -> BTreeMap<String, String> {
    walkdir::WalkDir::new(vault)
        .into_iter()
        .filter_entry(|e| !matches!(e.file_name().to_str(), Some(".git" | ".petit-poucet")))
        .map(Result::unwrap)
        .map(|entry| {
            let relative = entry.path().strip_prefix(vault).unwrap();
            let relative = relative.to_string_lossy().replace('\\', "/");
            let content = match entry.file_type().is_dir() {
                true => "<folder>".to_string(),
                false => String::from_utf8_lossy(&fs::read(entry.path()).unwrap()).into_owned(),
            };
            (relative, content)
        })
        .collect()
}

// A vault where `old` and `new` each hold notes, linked to from everywhere, committed.
fn split_vault() -> (TempDir, PathBuf) {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    let files = [
        (
            "Projects/old/_project.md",
            identity("github.com/me/old", "old"),
        ),
        (
            "Projects/old/alpha.md",
            note(
                "old",
                "alpha",
                "See [[Projects/old/beta#Steps|the beta steps]] and `[[Projects/old/beta]]`.",
            ),
        ),
        (
            "Projects/old/beta.md",
            note("old", "beta", "## Steps\n\nRun it."),
        ),
        (
            "Projects/new/_project.md",
            identity("github.com/me/new", "new"),
        ),
        (
            "Projects/new/gamma.md",
            note("new", "gamma", "Like [[Projects/old/alpha.md]]."),
        ),
        (
            "Preferences/delta.md",
            note(
                "all repos",
                "delta",
                "See [[Projects/old/alpha#Top]] and [[Projects/new/gamma]].",
            ),
        ),
        (
            "Topics/lab/epsilon.md",
            note("lab", "epsilon", "See [[Projects/old/beta|beta]]."),
        ),
    ];
    for (path, text) in files {
        write(&vault, path, &text);
    }
    git(&vault, &["add", "--all"]);
    git(&vault, &["commit", "--quiet", "-m", "user: notes"]);
    (home, vault)
}

// One read of a note of `old` and one of a note of `new`.
fn read_both(home: &Path) {
    let (mut child, mut client, _) = start(home);
    for path in ["Projects/old/alpha", "Projects/new/gamma"] {
        let (is_error, text) = client.call("memory_read", json!({"path": path}));
        assert!(!is_error, "{text}");
    }
    drop(client);
    assert!(child.wait().unwrap().success());
}

fn reads(vault: &Path) -> BTreeMap<String, u64> {
    let mut reads = BTreeMap::new();
    for entry in fs::read_dir(vault.join(".usage")).unwrap() {
        let text = fs::read_to_string(entry.unwrap().path()).unwrap();
        let usage: Value = serde_json::from_str(&text).unwrap();
        for (path, note) in usage["notes"].as_object().unwrap() {
            *reads.entry(path.clone()).or_default() += note["reads"].as_u64().unwrap();
        }
    }
    reads
}

fn merge(home: &Path, from: &str, into: &str) -> std::process::Output {
    petit_poucet(home)
        .args(["merge-project", from, into])
        .output()
        .unwrap()
}

fn merged(home: &Path) -> String {
    let output = merge(home, "old", "new");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    stdout(&output)
}

fn assert_merged(home: &Path, vault: &Path) {
    let check = petit_poucet(home).arg("check").output().unwrap();
    assert!(
        stdout(&check).contains("errors: 0, warnings: 0"),
        "{}",
        stdout(&check)
    );
    assert!(!vault.join("Projects/old").exists());
}

#[test]
fn merge_project_moves_notes_scopes_links_identity_and_read_counts() {
    let (home, vault) = split_vault();
    read_both(home.path());
    let commits = git_log(&vault).lines().count();

    assert_eq!(
        merged(home.path()),
        "moved 2 notes from Projects/old to Projects/new: [[Projects/new/alpha]], [[Projects/new/beta]]\n\
         links rewritten in: [[Preferences/delta]], [[Projects/new/alpha]], [[Projects/new/gamma]], [[Topics/lab/epsilon]]\n"
    );

    assert_merged(home.path(), &vault);
    let alpha = read(&vault, "Projects/new/alpha.md");
    assert_eq!(
        alpha,
        note(
            "new",
            "alpha",
            "See [[Projects/new/beta#Steps|the beta steps]] and `[[Projects/old/beta]]`."
        )
        // Rewritten as `memory_move` writes a header: same values.
        .replace("created: 2026-09-01", "created: \"2026-09-01\"")
        .replace("updated: 2026-09-02", "updated: \"2026-09-02\"")
        .replace("tags: [agent-memory]", "tags:\n- agent-memory"),
        "scope and links change, the dates stay"
    );
    assert!(read(&vault, "Projects/new/beta.md").contains("scope: new\n"));
    assert!(read(&vault, "Projects/new/gamma.md").contains("[[Projects/new/alpha.md]]"));
    assert!(read(&vault, "Preferences/delta.md").contains("[[Projects/new/alpha#Top]]"));
    assert!(read(&vault, "Topics/lab/epsilon.md").contains("[[Projects/new/beta|beta]]"));
    let joined = read(&vault, "Projects/new/_project.md");
    assert!(
        joined.contains("github.com/me/new") && joined.contains("github.com/me/old"),
        "{joined}"
    );
    assert_eq!(
        reads(&vault),
        BTreeMap::from([
            ("Projects/new/alpha".to_string(), 1),
            ("Projects/new/gamma".to_string(), 1),
        ])
    );
    let log = git_log(&vault);
    assert_eq!(log.lines().next(), Some(MERGE_COMMIT));
    assert_eq!(log.lines().count(), commits + 1, "{log}");
    assert_eq!(git_status(&vault), "");
}

#[test]
fn merge_project_takes_a_project_without_identity_and_works_without_autocommit() {
    let (home, vault) = split_vault();
    let config = home.path().join(".config/petit-poucet/config.toml");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(
        &config,
        text.replace("git_autocommit = true", "git_autocommit = false"),
    )
    .unwrap();
    fs::remove_file(vault.join("Projects/old/_project.md")).unwrap();
    // Finder leaves one in every folder it opens.
    write(&vault, "Projects/old/.DS_Store", "finder");
    let into = read(&vault, "Projects/new/_project.md");
    let commits = git_log(&vault);

    merged(home.path());

    assert_merged(home.path(), &vault);
    assert_eq!(read(&vault, "Projects/new/_project.md"), into);
    assert!(vault.join("Projects/new/beta.md").is_file());
    assert_eq!(git_log(&vault), commits);
}

#[test]
fn merge_project_moves_hundreds_of_notes_in_one_commit() {
    let (home, vault) = split_vault();
    // Long names: listed one by one to git, they would overflow a Windows command line.
    let names: Vec<String> = (0..400)
        .map(|i| format!("{i:03}-a-note-with-a-rather-long-name-as-saved-titles-give.md"))
        .collect();
    fs::remove_file(vault.join("Projects/old/alpha.md")).unwrap();
    fs::remove_file(vault.join("Projects/old/beta.md")).unwrap();
    for name in &names {
        write(
            &vault,
            &format!("Projects/old/{name}"),
            &note("old", name, "A fact."),
        );
    }
    git(&vault, &["add", "--all"]);
    git(&vault, &["commit", "--quiet", "-m", "user: many notes"]);
    let commits = git_log(&vault).lines().count();

    merged(home.path());

    for name in &names {
        assert!(vault.join("Projects/new").join(name).is_file(), "{name}");
    }
    assert!(!vault.join("Projects/old").exists());
    assert_eq!(git_log(&vault).lines().count(), commits + 1);
    assert_eq!(git_status(&vault), "");
}

fn assert_refused(home: &Path, vault: &Path, from: &str, into: &str, reasons: &[&str]) {
    let before = (snapshot(vault), git_log(vault));
    let output = merge(home, from, into);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{from} {into}: {error}");
    for reason in reasons {
        assert!(error.contains(reason), "{from} {into}: {error}");
    }
    assert_eq!((snapshot(vault), git_log(vault)), before, "{from} {into}");
}

#[test]
fn merge_project_refuses_unknown_and_identical_projects() {
    let (home, vault) = split_vault();
    let refused = |from, into, reason| assert_refused(home.path(), &vault, from, into, &[reason]);
    refused("nope", "new", "unknown project `nope`");
    refused("old", "nope", "unknown project `nope`");
    refused("Old", "new", "unknown project `Old`");
    refused("../old", "new", "unknown project `../old`");
    refused("old", "old", "`old` and `old` are the same project");
    refused("old", "OLD", "`old` and `OLD` are the same project");
}

#[test]
fn merge_project_refuses_a_bad_identity() {
    for (file, text, reason) in [
        (
            "Projects/old/_project.md",
            "not an identity",
            "Projects/old/_project.md is invalid",
        ),
        (
            "Projects/new/_project.md",
            "not an identity",
            "Projects/new/_project.md is invalid",
        ),
    ] {
        let (home, vault) = split_vault();
        write(&vault, file, text);
        assert_refused(home.path(), &vault, "old", "new", &[reason]);
    }
    let (home, vault) = split_vault();
    fs::remove_file(vault.join("Projects/new/_project.md")).unwrap();
    assert_refused(
        home.path(),
        &vault,
        "old",
        "new",
        &["Projects/new/_project.md is missing"],
    );
}

#[test]
fn merge_project_refuses_notes_both_projects_have() {
    let (home, vault) = split_vault();
    write(&vault, "Projects/new/alpha.md", &note("new", "one", "One."));
    // The same file on macOS and Windows.
    write(&vault, "Projects/new/Beta.md", &note("new", "two", "Two."));
    assert_refused(
        home.path(),
        &vault,
        "old",
        "new",
        &["both projects have: alpha.md, beta.md"],
    );
}

#[test]
fn merge_project_refuses_sync_conflict_copies() {
    let mark = "sync-conflict-20261026-101112-ABCDEF7";
    for copy in [
        format!("Projects/old/alpha.{mark}.md"),
        format!("Projects/new/gamma.{mark}.md"),
        format!("Projects/old/_project.{mark}.md"),
    ] {
        let (home, vault) = split_vault();
        write(&vault, &copy, "copy");
        assert_refused(home.path(), &vault, "old", "new", &["sync conflict", &copy]);
    }
}

#[test]
fn merge_project_refuses_any_other_file_in_the_merged_project() {
    for file in [
        "Projects/old/diagram.png",
        "Projects/old/drafts/idea.md",
        "Projects/old/.hidden.md",
    ] {
        let (home, vault) = split_vault();
        write(&vault, file, "keep me");
        let named = file
            .strip_prefix("Projects/old/")
            .unwrap()
            .split('/')
            .next()
            .unwrap();
        assert_refused(home.path(), &vault, "old", "new", &["not a note", named]);
    }
}

#[test]
fn merge_project_refuses_a_stignore_line_that_may_cover_either_project() {
    let mut slipped = Vec::new();
    for line in [
        "/Projects/old",
        "/Projects/new",
        "Projects/OLD/alpha.md",
        "(?d)/Projects/old/**",
        "new",
        "old/",
        "old/**",
        "old/*.md",
        "/Projects/ol*",
        "/Projects/{old,work}",
        "/Projects/[o]ld",
        "#include more-ignores",
        "*",
        "**",
        "/Projects",
        "/Projects/*",
        "/Projects/**",
    ] {
        let (home, vault) = split_vault();
        let ignored = read(&vault, ".stignore") + line + "\n";
        write(&vault, ".stignore", &ignored);
        let before = snapshot(&vault);
        let output = merge(home.path(), "old", "new");
        let error = String::from_utf8_lossy(&output.stderr);
        if output.status.success() || !error.contains(line) || snapshot(&vault) != before {
            slipped.push(line);
        }
    }
    assert_eq!(slipped, Vec::<&str>::new(), "not refused");
}

#[test]
fn merge_project_ignores_stignore_lines_that_cover_neither_project() {
    let (home, vault) = split_vault();
    let lines = [
        "*.tmp",
        "**/foo",
        "/Projects/work/**",
        "/Projects/older",
        "/Topics/old",
        "/Topics/[a]*",
        "(?d)/Preferences/{old,new}",
        "/Preferences/*",
    ];
    let ignored = read(&vault, ".stignore") + &lines.join("\n") + "\n";
    write(&vault, ".stignore", &ignored);
    merged(home.path());
}

// A note read here, then deleted on another machine, leaves its count behind.
#[test]
fn merge_project_moves_only_the_counts_of_the_notes_it_moves() {
    let (home, vault) = split_vault();
    read_both(home.path());
    let usage = fs::read_dir(vault.join(".usage"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut counts: Value = serde_json::from_str(&fs::read_to_string(&usage).unwrap()).unwrap();
    counts["notes"]["Projects/old/gamma"] = json!({"reads": 5, "last_read": "2026-09-01"});
    fs::write(&usage, counts.to_string()).unwrap();

    merged(home.path());

    assert_eq!(
        reads(&vault),
        BTreeMap::from([
            ("Projects/new/alpha".to_string(), 1),
            ("Projects/new/gamma".to_string(), 1),
            ("Projects/old/gamma".to_string(), 5),
        ])
    );
}

// The vault as an interrupted merge leaves it: `before`, with some of the files of the finished one.
struct Interrupted {
    home: TempDir,
    vault: PathBuf,
}

impl Interrupted {
    fn of(before: &Path) -> Interrupted {
        let home = TempDir::new().unwrap();
        copy_dir(before, home.path());
        let vault = home.path().join("vault");
        let config = home.path().join(".config/petit-poucet/config.toml");
        let text = fs::read_to_string(&config).unwrap();
        let moved = toml::Value::String(vault.display().to_string());
        let text: String = text
            .lines()
            .map(|line| match line.starts_with("vault = ") {
                true => format!("vault = {moved}\n"),
                false => format!("{line}\n"),
            })
            .collect();
        fs::write(&config, text).unwrap();
        Interrupted { home, vault }
    }
}

#[test]
fn running_an_interrupted_merge_again_finishes_it() {
    let (before, vault) = split_vault();
    read_both(before.path());
    git(&vault, &["add", "--all"]);
    git(&vault, &["commit", "--quiet", "-m", "user: reads"]);
    let finished = Interrupted::of(before.path());
    merged(finished.home.path());
    let expected = snapshot(&finished.vault);
    let identity_joined = expected["Projects/new/_project.md"].clone();

    let rewritten = [
        ("Projects/old/alpha.md", "Projects/new/alpha.md"),
        ("Projects/old/beta.md", "Projects/new/beta.md"),
        ("Projects/new/gamma.md", "Projects/new/gamma.md"),
        ("Preferences/delta.md", "Preferences/delta.md"),
        ("Topics/lab/epsilon.md", "Topics/lab/epsilon.md"),
    ];
    let move_counts = |vault: &Path| {
        for (file, text) in expected.iter().filter(|(f, _)| f.starts_with(".usage/")) {
            if text != "<folder>" {
                write(vault, file, text);
            }
        }
    };
    let join = |vault: &Path| {
        move_counts(vault);
        write(vault, "Projects/new/_project.md", &identity_joined);
    };
    let rewrite = |vault: &Path, count: usize| {
        join(vault);
        for (file, after) in &rewritten[..count] {
            write(vault, file, &expected[*after]);
        }
    };
    let move_note = |vault: &Path, name: &str| {
        fs::rename(
            vault.join(format!("Projects/old/{name}.md")),
            vault.join(format!("Projects/new/{name}.md")),
        )
        .unwrap();
    };
    let move_all = |vault: &Path| {
        rewrite(vault, rewritten.len());
        move_note(vault, "alpha");
        move_note(vault, "beta");
    };
    let remove_identity = |vault: &Path| {
        move_all(vault);
        fs::remove_file(vault.join("Projects/old/_project.md")).unwrap();
    };
    let remove_folder = |vault: &Path| {
        remove_identity(vault);
        fs::remove_dir(vault.join("Projects/old")).unwrap();
    };
    let write_index = |vault: &Path| {
        remove_folder(vault);
        write(vault, "Index.md", &expected["Index.md"]);
    };
    type Step<'a> = (&'a str, Box<dyn Fn(&Path) + 'a>);
    let steps: Vec<Step> = vec![
        ("counts moved", Box::new(move_counts)),
        ("identity joined", Box::new(join)),
        ("one scope rewritten", Box::new(|v| rewrite(v, 1))),
        ("links half rewritten", Box::new(|v| rewrite(v, 3))),
        ("all rewritten", Box::new(|v| rewrite(v, rewritten.len()))),
        (
            "one note moved",
            Box::new(|v| {
                rewrite(v, rewritten.len());
                move_note(v, "alpha");
            }),
        ),
        ("all moved", Box::new(move_all)),
        ("identity removed", Box::new(remove_identity)),
    ];

    for (step, leave) in &steps {
        let state = Interrupted::of(before.path());
        leave(&state.vault);
        let output = merge(state.home.path(), "old", "new");
        assert!(
            output.status.success(),
            "{step}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(snapshot(&state.vault), expected, "{step}");
        assert_eq!(git_status(&state.vault), "", "{step}");
        assert_eq!(
            git_log(&state.vault).lines().next(),
            Some(MERGE_COMMIT),
            "{step}"
        );
    }
    // `from` is gone: the merge is done, and a session start tidies the rest.
    let tidied: Vec<Step> = vec![
        ("folder removed", Box::new(remove_folder)),
        ("index written", Box::new(write_index)),
        (
            "staged, not committed",
            Box::new(|v| {
                write_index(v);
                git(v, &["add", "--all"]);
            }),
        ),
    ];
    for (step, leave) in &tidied {
        let state = Interrupted::of(before.path());
        leave(&state.vault);
        session_start(state.home.path(), "claude");
        assert_eq!(snapshot(&state.vault), expected, "{step}");
        assert_eq!(git_status(&state.vault), "", "{step}");
    }
    assert_refused(
        finished.home.path(),
        &finished.vault,
        "old",
        "new",
        &["unknown project `old`"],
    );
}

// A checkout with one commit, so that it can have worktrees.
fn checkout(dir: &Path, remote: &str) {
    fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "--quiet"]);
    git(dir, &["commit", "--quiet", "--allow-empty", "-m", "first"]);
    git(dir, &["remote", "add", "origin", remote]);
}

fn save(client: &mut Client, dir: &Path, title: &str) -> String {
    let (is_error, reply) = client.call(
        "memory_save",
        json!({"type": "project", "project_dir": dir, "title": title,
               "summary": format!("{title} summary"), "fact": "A fact.",
               "source": "test on 2027-01-01", "how_to_apply": "Test."}),
    );
    assert!(!is_error, "{reply}");
    reply
}

// What an agent's session in `dir` loads; it also records where the project is checked out.
fn loaded(client: &mut Client, dir: &Path) -> String {
    client.call("memory_index", json!({"project_dir": dir})).1
}

// The command a reply gives, typed into the platform's shell.
fn run_printed(home: &Path, reply: &str) -> std::process::Output {
    let line = reply
        .lines()
        .find(|l| l.contains(" merge-project "))
        .unwrap_or_else(|| panic!("no merge command in {reply}"));
    let command = line
        .split_once("then run `")
        .unwrap()
        .1
        .strip_suffix('`')
        .unwrap();
    #[cfg(unix)]
    {
        command_for(Path::new("sh"), home)
            .args(["-c", command])
            .output()
            .unwrap()
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command_for(Path::new("cmd"), home)
            .raw_arg(format!("/c {command}"))
            .output()
            .unwrap()
    }
}

// A repo whose remote changed gets a second project on its next save, made from `second_checkout`.
fn a_split_is_said_and_merged(folder: &str, second_checkout: &str, new: &str) {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    let repo = home.path().join("src").join(folder);
    checkout(&repo, "git@github.com:me/app.git");
    let second = home.path().join("src").join(second_checkout);
    if second != repo {
        git(
            &repo,
            &["worktree", "add", "--quiet", second.to_str().unwrap()],
        );
    }
    let (mut child, mut client, _) = start(home.path());
    assert_eq!(
        save(&mut client, &repo, "First"),
        format!("saved Projects/{folder}/first")
    );
    loaded(&mut client, &repo);
    assert_eq!(
        save(&mut client, &repo, "Second"),
        format!("saved Projects/{folder}/second")
    );

    git(
        &repo,
        &["remote", "set-url", "origin", "git@github.com:me/tool.git"],
    );
    let reply = save(&mut client, &second, "Third");
    let lines: Vec<&str> = reply.lines().collect();
    assert_eq!(lines[0], format!("saved Projects/{new}/third"));
    assert!(
        lines.len() == 2
            && lines[1].starts_with(&format!(
                "this checkout was project `{folder}`; if the repo was renamed, ask the user, then run `"
            )),
        "{reply}"
    );

    let output = run_printed(home.path(), &reply);
    assert!(
        output.status.success(),
        "{reply}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let old_clone = home.path().join("elsewhere/clone");
    checkout(&old_clone, "https://github.com/me/app");
    for dir in [&repo, &second, &old_clone] {
        let index = loaded(&mut client, dir);
        for name in ["[[first]]", "[[second]]", "[[third]]"] {
            assert!(index.contains(name), "{}: {index}", dir.display());
        }
    }
    drop(client);
    assert!(child.wait().unwrap().success());
}

#[test]
fn a_save_that_splits_a_project_prints_the_command_that_merges_it() {
    a_split_is_said_and_merged("my app", "my app", "me-tool");
}

#[test]
fn a_split_from_a_worktree_is_said_too() {
    a_split_is_said_and_merged("app", "app-worktree", "app-worktree");
}

#[test]
fn a_new_project_says_nothing_about_other_repos_or_merged_projects() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    let app = home.path().join("src/app");
    let web = home.path().join("src/web");
    checkout(&app, "git@github.com:me/app.git");
    checkout(&web, "git@github.com:me/web.git");
    let (mut child, mut client, _) = start(home.path());
    save(&mut client, &app, "First");
    loaded(&mut client, &app);
    assert_eq!(save(&mut client, &web, "Other"), "saved Projects/web/other");

    // The project this checkout was recorded under is gone.
    fs::remove_dir_all(vault.join("Projects/app")).unwrap();
    git(
        &app,
        &["remote", "set-url", "origin", "git@github.com:me/tool.git"],
    );
    assert_eq!(save(&mut client, &app, "Again"), "saved Projects/app/again");
    drop(client);
    assert!(child.wait().unwrap().success());
}

// PowerShell and Git Bash expand `$` even inside double quotes, so no command is given.
#[cfg(windows)]
#[test]
fn a_split_of_a_project_a_windows_shell_would_mangle_gives_no_command() {
    let home = TempDir::new().unwrap();
    let vault = home.path().join("vault");
    petit_poucet(home.path())
        .args(["init", vault.to_str().unwrap()])
        .assert()
        .success();
    let repo = home.path().join("src/my$app");
    checkout(&repo, "git@github.com:me/app.git");
    let (mut child, mut client, _) = start(home.path());
    save(&mut client, &repo, "First");
    loaded(&mut client, &repo);
    git(
        &repo,
        &["remote", "set-url", "origin", "git@github.com:me/tool.git"],
    );
    assert_eq!(
        save(&mut client, &repo, "Second"),
        "saved Projects/me-tool/second\nthis checkout was project `my$app`; if the repo was renamed, ask the user"
    );
    drop(client);
    assert!(child.wait().unwrap().success());
}
