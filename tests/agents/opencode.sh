#!/bin/sh
# Installs petit-poucet into the real OpenCode with `setup`, then runs a session against the mock model:
# its plugin, MCP server and skills all reach the model.
. "$(dirname "$0")/lib.sh"

# OpenCode follows XDG; setup writes ~/.config/opencode, where XDG points by default.
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME XDG_STATE_HOME
export OPENCODE_DISABLE_AUTOUPDATE=1 OPENCODE_DISABLE_MODELS_FETCH=1
# OpenCode's Code Mode offers MCP tools through its `execute` tool, which runs code calling them.
export REVIEW_TOOL=execute REVIEW_ARGS='{"code": "return await tools[\"petit-poucet\"].memory_review({})"}'
export READ_TOOL=execute READ_ARGS='{"code": "return await tools[\"petit-poucet\"].memory_read({path: \"{name}\"})"}'
# A JSON object is a JS object literal too, once its quotes are escaped for the code string.
export SAVE_TOOL=execute SAVE_ARGS="{\"code\": \"return await tools[\\\"petit-poucet\\\"].memory_save($(printf '%s' "$preference_json" | sed 's/"/\\"/g'))\"}"
start_model
mkdir -p "$HOME/.config/opencode"
cat > "$HOME/.config/opencode/opencode.json" <<JSON
{
  "model": "mock/mock",
  "share": "disabled",
  "providers": {"mock": {
    "package": "@opencode/ai/providers/openai-compatible",
    "settings": {"baseURL": "$model_url/v1", "apiKey": "dummy"},
    "models": {"mock": {"name": "mock"}}
  }}
}
JSON
has "$("$pp" setup)" '^OpenCode: set up'
git -C "$HOME/agent-memory" config user.name test
git -C "$HOME/agent-memory" config user.email test@example.invalid
doctor
oversize_memory opencode
# Keep the plugin instance alive across CLI commands; run alone falls back to one server per command.
opencode serve --service --port 0 </dev/null > "$HOME/service-start" &
service_pid=$!
trap 'opencode service stop >/dev/null 2>&1 || kill "$service_pid" 2>/dev/null; kill "$model_pid"' EXIT
deadline=$(($(date +%s) + 30))
until grep -q '^server listening on ' "$HOME/service-start"; do
  kill -0 "$service_pid" 2>/dev/null || fail "OpenCode service exited before listening"
  [ "$(date +%s)" -lt "$deadline" ] || fail "OpenCode service did not start in 30 s"
  sleep 0.1
done
work=$(mktemp -d)
cd "$work"
opencode run warm-up </dev/null >/dev/null
: > "$calls"
continue=
for turn in one two three; do
  opencode run $continue --format json "$turn" </dev/null > "$HOME/answer.jsonl"
  continue=--continue
done
failed=0
node "$repo/tests/agents/opencode-cli.mjs" "$calls" "$HOME" "$HOME/answer.jsonl" 3 "$HOME/first-three.jsonl" || failed=1
# Code Mode lists the tools in a catalog; the server's instructions come with them.
all_calls=$calls
calls="$HOME/first-three.jsonl"
check_calls "petit-poucet holds the user's memory" --no-reminder
calls=$all_calls
for turn in four five; do
  opencode run --continue --format json "$turn" </dev/null > "$HOME/answer.jsonl"
  case "$turn" in four) count=4 ;; five) count=5 ;; esac
  node "$repo/tests/agents/opencode-cli.mjs" "$calls" "$HOME" "$HOME/answer.jsonl" "$count" || failed=1
done
cd "$repo"
check_update

big_vault
cd "$work"
# opencode run can't ask for approval: --auto approves the tool call, as a user would.
opencode run --auto petit-poucet-review </dev/null >/dev/null
cd "$repo"
check_review

probe_note opencode
cd "$work"
opencode run --auto petit-poucet-read </dev/null >/dev/null
cd "$repo"
check_read

before_save
cd "$work"
node "$repo/tests/agents/opencode-acp.mjs" "$calls" "$HOME" || failed=1
cd "$repo"
check_save
grep -q -F 'A fact.' "$HOME/agent-memory/Preferences/scope-probe.md" || fail "ACP did not save the fact"
[ "$failed" -eq 0 ] || fail "OpenCode reminder regression"

has "$("$pp" setup --check)" '^OpenCode: set up'

has "$("$pp" setup --uninstall)" '^OpenCode: removed'
if opencode mcp list 2>&1 | grep -q petit-poucet; then fail "OpenCode still lists petit-poucet"; fi
echo "opencode: ok"
