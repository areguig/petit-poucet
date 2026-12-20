#!/bin/sh
# Installs petit-poucet into the real Claude Code with `setup`, replacing the old plugin, then runs a session
# against the mock model: its hooks, MCP server and skills all reach the model.
. "$(dirname "$0")/lib.sh"

mkdir -p "$HOME/.claude"

install_old_plugin claude
out=$("$pp" setup)
has "$out" '^Claude Code: set up'
# setup replaces the old plugin where there is one.
if [ -z "$windows" ]; then
  has "$out" '^Claude Code: removed its old petit-poucet plugin'
  if claude plugin list 2>&1 | grep -q 'petit-poucet@'; then fail "the old plugin is still installed"; fi
fi
# Listed, not health-checked: since 2.1.353 an untrusted folder shows "Not checked"; the sessions below prove it connects.
has "$(claude mcp list 2>&1)" '^petit-poucet: .*petit-poucet.* serve '
has "$("$pp" setup --check)" '^Claude Code skills: installed'
doctor
oversize_memory claude

export REVIEW_TOOL=mcp__petit-poucet__memory_review
export READ_TOOL=mcp__petit-poucet__memory_read READ_ARGS='{"path": "{name}"}'
export SAVE_TOOL=mcp__petit-poucet__memory_save SAVE_ARGS="$preference_json"
start_model
cd "$(mktemp -d)"
resume=
for turn in one two three; do
  # Tool search on, as for users on Anthropic's API: the tools every session uses must still come with their schemas.
  ENABLE_TOOL_SEARCH=true ANTHROPIC_BASE_URL="$model_url" ANTHROPIC_API_KEY=dummy claude -p $resume "$turn" </dev/null >/dev/null
  resume=--continue
done
cd "$repo"
# `claude -p` marks its sessions sdk-cli: nobody reads a reminder there (#245).
check_calls mcp__petit-poucet__memory_search --no-reminder --loaded=mcp__petit-poucet__memory_read,mcp__petit-poucet__memory_save,mcp__petit-poucet__memory_search
check_update

big_vault
cd "$(mktemp -d)"
ANTHROPIC_BASE_URL="$model_url" ANTHROPIC_API_KEY=dummy claude -p petit-poucet-review \
  --allowedTools mcp__petit-poucet__memory_review </dev/null >/dev/null
cd "$repo"
check_review

probe_note claude
cd "$(mktemp -d)"
ANTHROPIC_BASE_URL="$model_url" ANTHROPIC_API_KEY=dummy claude -p petit-poucet-read \
  --allowedTools mcp__petit-poucet__memory_read </dev/null >/dev/null
cd "$repo"
check_read

before_save
cd "$(mktemp -d)"
ANTHROPIC_BASE_URL="$model_url" ANTHROPIC_API_KEY=dummy claude -p petit-poucet-save \
  --allowedTools mcp__petit-poucet__memory_save </dev/null >/dev/null
cd "$repo"
check_save

has "$("$pp" setup --uninstall)" '^Claude Code: removed'
if claude mcp list 2>&1 | grep -q petit-poucet; then fail "Claude Code still lists petit-poucet"; fi
echo "claude: ok"
