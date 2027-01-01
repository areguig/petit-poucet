# Contributing

How the code is built, tested and released. The working rules for agents and contributors (tests first, clean code, one pull request per issue) are in [AGENTS.md](AGENTS.md); the design in [docs/PLAN.md](docs/PLAN.md) and [docs/architecture.md](docs/architecture.md).

## Branches

`main` is what users get (the install script and the site come from it): it only ever holds released versions. Each version is built on its own branch cut from `main` after the previous release (e.g. `v0.3`): pull requests for that version target it. Documentation-only changes (README, `site/`, `docs/`) go to `main` directly, as long as they describe the released version. They start no tests, except `site/install.md` and `docs/releases/`, which `cargo test` reads.

## Building and testing

Before each commit: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.

The skills (`skills/`) and the `memory-cleanup` prompt (`agents/`) are embedded in the binary: `setup` writes them for each agent in its own format.

CI, Agents and Syncthing run on every pull request, and on every push to `main` or a version branch (`v*`), with or without a pull request. So a push to a version branch with an open release pull request to `main` runs them twice: once for the push, once for the pull request. Any other branch without a pull request gets no run, and neither does a change to documentation alone, except that `site/install.md` and `docs/releases/` still run CI, whose tests read them (the `paths` in each workflow say what counts). A new push cancels the older run of the same pull request or branch.

Each supported agent has a script in `tests/agents/` that installs petit-poucet into that agent's real CLI, in a throwaway HOME so your own config is never touched: `cargo build --release && npm ci --prefix tests/agents && sh tests/agents/codex.sh` (or `claude.sh`, `copilot.sh`, `cursor.sh`, `antigravity.sh`, `opencode.sh`, `omp.sh`). The Agents workflow runs them on Linux, macOS and Windows with a pinned version of each agent on pull requests and on pushes to `main` or a version branch, and with each agent's latest release every week. Except Cursor's, which can't use another model, each script then runs a three-turn session against a mock model ([aimock](https://github.com/CopilotKit/llmock), in `tests/agents/model.mjs`) and checks every request the agent sent: the memory is there once, petit-poucet's tools and skills are offered, and the save reminder comes due after the third turn. OpenCode also tests ACP and checks that the reminder arrives in the next user turn's system context.

A change under `tests/agents/` is run with `sh tests/agents/isolated.sh <agent>` for every installed agent before it is pushed (mock model, throwaway HOME).

Try a local build before any release: `cargo build --release && ./target/release/petit-poucet setup` points every agent at that build. Run `setup` from the installed binary afterwards to point them back.

`tests/syncthing.rs` runs two real Syncthing instances, pairs them with `petit-poucet sync` and checks what syncs, what doesn't, and how a conflict is reported. It needs a Syncthing binary, so `cargo test` skips it: run `SYNCTHING=/path/to/syncthing cargo test --test syncthing -- --ignored` whenever you change sync, conflicts, `check` messages, usage or session start. The Syncthing workflow runs it on Linux, macOS and Windows with a pinned release.

Before a release, `sh tests/trial/sync.sh <petit-poucet built for linux x86_64>` runs the whole flow with real Claude Code on Haiku: three containers (Debian and Fedora with their own Syncthing v1, Ubuntu with Syncthing v2) set up, pair with `petit-poucet sync`, share a note, and have the agent merge a conflict made while one machine was offline. It needs Docker and a token from `claude setup-token` in `~/.config/pp-trial/claude-token`.

## Releasing

Only after the change was tried locally:

1. On the version branch, set the new version in `Cargo.toml` and finish the release notes in `docs/releases/vX.Y.Z.md` (`cargo test` fails until the notes for the crate's version exist).
2. Merge the version branch into `main` with a pull request that lists `Closes #…` for its issues, then tag `vX.Y.Z` on `main` and push the tag: the release workflow builds the six binaries (macOS, Linux and Windows, each on x64 and ARM) and publishes them with their checksums and the notes. Until it's done (a few minutes), `main` describes a version the install scripts can't download yet.
3. Delete the version branch, after moving its still-open pull requests to the next version's branch. A fix needed before the next version is ready gets its own patch branch from `main`, named `vX.Y.Z-fixes` (e.g. `v0.3.1-fixes`: the tag `v0.3.1` must not share its name); once released, merge `main` into the branch in progress.
