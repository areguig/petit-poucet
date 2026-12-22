use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::{Value, json};

const TEST_WORKFLOWS: [&str; 3] = ["ci.yml", "agents.yml", "syncthing.yml"];

fn workflow(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(".github/workflows")
        .join(name);
    let text = fs::read_to_string(&path).unwrap();
    serde_saphyr::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"))
}

// A job without its own permissions gets the workflow's, or the repository default if neither is set.
fn permissions_by_job(workflow: &Value) -> BTreeMap<String, Value> {
    workflow["jobs"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, job)| {
            let permissions = job.get("permissions").unwrap_or(&workflow["permissions"]);
            (name.clone(), permissions.clone())
        })
        .collect()
}

// Only the job that publishes a release may write to the repository (#173).
#[test]
fn only_the_release_job_can_write_to_the_repository() {
    let read = json!({"contents": "read"});
    assert_eq!(
        permissions_by_job(&workflow("release.yml")),
        BTreeMap::from([
            ("build".to_string(), read.clone()),
            ("release".to_string(), json!({"contents": "write"})),
        ])
    );
    for (name, job) in [
        ("agents.yml", "install"),
        ("ci.yml", "check"),
        ("syncthing.yml", "sync"),
    ] {
        assert_eq!(
            permissions_by_job(&workflow(name)),
            BTreeMap::from([(job.to_string(), read.clone())]),
            "{name}"
        );
    }
}

// Finds a step by what it does, so action versions and harmless extra steps don't matter.
fn step(job: &Value, does: impl Fn(&Value) -> bool) -> (usize, &Value) {
    job["steps"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .find(|(_, step)| does(step))
        .unwrap_or_else(|| panic!("no such step in {job}"))
}

fn uses(action: &str) -> impl Fn(&Value) -> bool {
    move |step| {
        step["uses"]
            .as_str()
            .is_some_and(|uses| uses.starts_with(&format!("{action}@")))
    }
}

// Pull requests build and upload the packages; only a tag push reaches the job that publishes them.
#[test]
fn pull_requests_package_and_only_tags_publish() {
    let release = workflow("release.yml");
    assert_eq!(
        release["on"],
        json!({
            "push": {"tags": ["v*"]},
            "pull_request": {"paths": [".github/workflows/release.yml", "install.sh", "install.ps1", "Cargo.toml", "Cargo.lock"]},
        })
    );
    let build = &release["jobs"]["build"];
    assert_eq!(build.get("if"), None);
    let (_, upload) = step(build, uses("actions/upload-artifact"));
    assert_eq!(upload.get("if"), None);
    assert_eq!(
        upload["with"],
        json!({"name": "${{ matrix.target }}", "path": "petit-poucet-*"})
    );

    let publish = &release["jobs"]["release"];
    assert_eq!(publish["needs"], "build");
    assert_eq!(publish["if"], "github.event_name == 'push'");
    assert_eq!(publish["permissions"], json!({"contents": "write"}));
    let (downloaded_at, download) = step(publish, uses("actions/download-artifact"));
    assert_eq!(
        download["with"],
        json!({"path": "dist", "merge-multiple": true})
    );
    let (published_at, _) = step(publish, |step| {
        step["run"]
            .as_str()
            .is_some_and(|run| run.starts_with("gh release create ") && run.contains(" dist/* "))
    });
    assert!(downloaded_at < published_at);
}

// GitHub's path filters, for the forms these workflows use: the last pattern that matches a file decides,
// and one file that counts is enough to run.
fn runs_for(paths: &Value, files: &[&str]) -> bool {
    let matches = |pattern: &str, file: &str| match pattern.strip_suffix("**") {
        Some(folder) => {
            assert!(folder.is_empty() || folder.ends_with('/'), "{pattern}");
            assert!(!folder.contains(['*', '?', '[']), "{pattern}");
            file.starts_with(folder)
        }
        None => {
            assert!(!pattern.contains(['*', '?', '[']), "{pattern}");
            file == pattern
        }
    };
    files.iter().any(|file| {
        paths
            .as_array()
            .expect("a paths filter")
            .iter()
            .map(|pattern| pattern.as_str().unwrap())
            .fold(false, |counts, pattern| match pattern.strip_prefix('!') {
                Some(excluded) => counts && !matches(excluded, file),
                None => counts || matches(pattern, file),
            })
    })
}

// Documentation alone runs nothing, except the pages CI's own tests read.
#[test]
fn documentation_alone_skips_the_tests() {
    let docs: &[&[&str]] = &[
        &["README.md"],
        &["CONTRIBUTING.md"],
        &["docs/design.md"],
        &["site/index.html"],
        &["README.md", "docs/a/b.md", "site/img/a.png"],
    ];
    let read_by_ci: &[&[&str]] = &[
        &["site/install.md"],
        &["docs/releases/v1.0.0.md"],
        &["README.md", "site/install.md"],
    ];
    let code: &[&[&str]] = &[
        &["src/main.rs"],
        &["Cargo.lock"],
        &[".github/workflows/ci.yml"],
        &["README.md", "src/main.rs"],
        &["src/main.rs", "docs/design.md"],
    ];
    for name in TEST_WORKFLOWS {
        let workflow = workflow(name);
        for event in ["push", "pull_request"] {
            let paths = &workflow["on"][event]["paths"];
            for files in docs {
                assert!(!runs_for(paths, files), "{name} {event} {files:?}");
            }
            for files in read_by_ci {
                assert_eq!(
                    runs_for(paths, files),
                    name == "ci.yml",
                    "{name} {event} {files:?}"
                );
            }
            for files in code {
                assert!(runs_for(paths, files), "{name} {event} {files:?}");
            }
        }
    }
}

// A pull request's branch gets its run from the pull request, not a second one from the push.
#[test]
fn pushes_run_the_tests_only_on_main_and_version_branches() {
    for name in TEST_WORKFLOWS {
        let on = &workflow(name)["on"];
        let paths = &on["push"]["paths"];
        assert_eq!(
            on["push"],
            json!({"branches": ["main", "v*"], "paths": paths}),
            "{name}"
        );
        assert_eq!(on["pull_request"], json!({"paths": paths}), "{name}");
    }
}

// The event is in the group so that a push to main and the weekly run don't cancel each other.
#[test]
fn a_newer_commit_cancels_the_older_test_run() {
    for name in TEST_WORKFLOWS {
        assert_eq!(
            workflow(name)["concurrency"],
            json!({
                "group": "${{ github.workflow }}-${{ github.event_name }}-${{ github.ref }}",
                "cancel-in-progress": true,
            }),
            "{name}"
        );
    }
}

#[test]
fn a_tag_release_is_never_cancelled() {
    assert_eq!(
        workflow("release.yml")["concurrency"],
        json!({
            "group": "${{ github.workflow }}-${{ github.ref }}",
            "cancel-in-progress": "${{ github.event_name == 'pull_request' }}",
        })
    );
}

// Caches saved by pull requests would exceed GitHub's 10 GB and evict the base branches' ones.
#[test]
fn pull_requests_never_save_the_build_cache() {
    for name in TEST_WORKFLOWS {
        for job in workflow(name)["jobs"].as_object().unwrap().values() {
            let (_, cache) = step(job, uses("Swatinem/rust-cache"));
            assert_eq!(
                cache["with"]["save-if"], "${{ github.event_name != 'pull_request' }}",
                "{name}"
            );
        }
    }
}
