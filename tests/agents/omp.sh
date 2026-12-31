#!/bin/sh
# Installs petit-poucet into the real omp with `setup`, then runs a session against the mock model:
# its extension, MCP server and skills all reach the model.
. "$(dirname "$0")/lib.sh"

export REVIEW_TOOL=mcp__petit_poucet_memory_review
export READ_TOOL=mcp__petit_poucet_memory_read READ_ARGS='{"path": "{name}"}'
export SAVE_TOOL=mcp__petit_poucet_memory_save SAVE_ARGS="$preference_json"
# The mock model as omp's provider.
use_mock_model() {
  start_model
  mkdir -p "$HOME/.omp/agent"
  cat > "$HOME/.omp/agent/models.yml" <<YAML
providers:
  mock:
    baseUrl: $model_url/v1
    apiKey: dummy
    api: openai-completions
    models: [{id: mock, name: mock}]
YAML
}
use_mock_model
# A named profile in the environment would otherwise take omp's setting away from the folder setup works on.
# Run from a project whose own omp config is invalid: omp would quarantine it if setup ran omp there.
project_config="$HOME/project/.omp/config.yml"
mkdir -p "$(dirname "$project_config")"
printf -- '- not a mapping\n' > "$project_config"
has "$(cd "$HOME/project" && OMP_PROFILE=elsewhere "$pp" setup)" '^omp: set up'
[ "$(cat "$project_config")" = "- not a mapping" ] || fail "setup changed or moved the project's omp config"
[ ! -e "$HOME/.omp/profiles/elsewhere" ] || fail "setup wrote into omp's named profile"
# The extension's memory rows are drawn only with this setting, which omp keeps off by default.
[ "$(omp config get extensionRenderers.transcriptPresenters)" = true ] || fail "setup left omp's transcript presenters off"
# in_home <dir> <command…>: runs it with <dir> as the home folder, which Windows programs take from USERPROFILE.
in_home() {
  home=$1
  shift
  case "${windows:-}" in
    1) HOME="$home" USERPROFILE=$(cygpath -w "$home") env -u COPILOT_HOME -u CODEX_HOME -u HERMES_HOME "$@" ;;
    *) HOME="$home" "$@" ;;
  esac
}
# Older settings omp hasn't moved to config.yml: setup can't read the user's choice there, so it leaves them as they are.
for old in settings.json agent.db; do
  other="$HOME/unmigrated-$old"
  agent="$other/.omp/agent"
  mkdir -p "$agent"
  case $old in
    settings.json) echo '{"extensionRenderers": {"transcriptPresenters": false}}' > "$agent/settings.json" ;;
    agent.db) (cd "$(mktemp -d)" && OMP_SKIP_SETUP=1 in_home "$other" omp config get extensionRenderers.transcriptPresenters >/dev/null) ;;
  esac
  before=$(cksum < "$agent/$old")
  has "$(in_home "$other" "$pp" setup)" "^omp: set up .*memory work drawn in full: left as it is: omp hasn't moved .*$old to config.yml yet"
  [ "$(cksum < "$agent/$old")" = "$before" ] || fail "setup changed omp's $old"
  [ ! -e "$agent/config.yml" ] || fail "setup made omp migrate its $old"
  [ -f "$agent/extensions/petit-poucet.js" ] || fail "setup left out the extension next to $old"
done
doctor
oversize_memory omp
# A subagent of its own folder: omp skips ~/.claude/agents.
[ -f "$HOME/.omp/agent/agents/memory-cleanup.md" ] || fail "no memory-cleanup subagent for omp"

cd "$(mktemp -d)"
# Each message is a turn of the same session; the reminder the extension sends after the third is a fourth.
omp -p --model mock/mock --no-title one two three </dev/null >/dev/null
cd "$repo"
check_calls "mcp__petit_poucet_memory_save"
check_update

big_vault
cd "$(mktemp -d)"
omp -p --model mock/mock --no-title --approval-mode yolo petit-poucet-review </dev/null >/dev/null
cd "$repo"
check_review

probe_note omp
cd "$(mktemp -d)"
omp -p --model mock/mock --no-title --approval-mode yolo petit-poucet-read </dev/null >/dev/null
cd "$repo"
check_read

before_save
cd "$(mktemp -d)"
omp -p --model mock/mock --no-title --approval-mode yolo petit-poucet-save </dev/null >/dev/null
cd "$repo"
check_save

# Sessions where the agent can't save, so a reminder would ask for the impossible: no reminder (#245).
# Without petit-poucet's MCP server, as an ACP client started one; with the server but memory_save turned off.
no_save_session() {
  : > "$calls"
  cd "$(mktemp -d)"
  # omp waits 250 ms for MCP servers, then adds a late server's tools: no-save.js would run before memory_save exists.
  OMP_MCP_STARTUP_TIMEOUT_MS=0 omp -p --model mock/mock --no-title "$@" one two three </dev/null >/dev/null
  cd "$repo"
  [ "$(wc -l < "$calls")" -eq 3 ] || fail "expected 3 calls without memory_save ($*), got $(wc -l < "$calls")"
  if grep -q "Memory check" "$calls"; then fail "a session without memory_save ($*) got the reminder"; fi
  status=0
  node "$repo/tests/agents/offered.mjs" "$calls" mcp__petit_poucet_memory_save || status=$?
  [ "$status" -eq 1 ] || fail "memory_save reached the model, or the log is unreadable ($*): status $status"
}
no_save_session --only-mcp=another-server
cat > "$HOME/no-save.js" <<'JS'
export default function (pi) {
  pi.on("session_start", () => pi.setActiveTools(pi.getActiveTools().filter((name) => !name.endsWith("memory_save"))));
}
JS
no_save_session -e "$HOME/no-save.js"

# What the user sees (#260): interactive omp, with a mock model whose memory check searches and saves.
kill "$model_pid"
: > "$calls"
export CHECK_SEARCH_TOOL=mcp__petit_poucet_memory_search CHECK_SEARCH_ARGS='{"query": "probe", "project_dir": "/tmp"}'
export ANSWER="The answer the user wants to read." CHECK_DONE="Memory checked."
export SAVE_ARGS='{"type": "feedback", "scope": "all repos", "title": "Screen probe", "summary": "screen probe", "fact": "A fact.", "source": "the agent test", "how_to_apply": "Never."}'
use_mock_model
node "$repo/tests/agents/omp_screen.mjs" "$calls" screen-probe || fail "interactive omp didn't draw the memory check as one row below the answer"

# The same check with the memory tools run as bash commands, the search mixed with a shell command (#281).
kill "$model_pid"
: > "$calls"
export CHECK_SEARCH_TOOL=bash SAVE_TOOL=bash SHELL_OUTPUT=shell-output
CHECK_SEARCH_ARGS=$(cat <<'JSON'
{"command": "mcp__petit_poucet_memory_search -j '{\"query\": \"probe\", \"project_dir\": \"/tmp\"}'; printf '%s-%s\\n' shell output"}
JSON
)
SAVE_ARGS=$(cat <<'JSON'
{"command": "mcp__petit_poucet_memory_save -j '{\"type\": \"feedback\", \"scope\": \"all repos\", \"title\": \"Bash probe\", \"summary\": \"bash probe\", \"fact\": \"Another fact.\", \"source\": \"the agent test\", \"how_to_apply\": \"Never.\"}'"}
JSON
)
use_mock_model
node "$repo/tests/agents/omp_screen.mjs" "$calls" bash-probe || fail "interactive omp didn't draw the memory work run through bash as expected"

has "$("$pp" setup --check)" '^omp: set up'

has "$("$pp" setup --uninstall)" '^omp: removed'
[ ! -f "$HOME/.omp/agent/extensions/petit-poucet.js" ] || fail "the extension is still there"
echo "omp: ok"
