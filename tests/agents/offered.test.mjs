// Fixture test of offered.mjs: the recorder stores each request body as a string, so a tool name is only seen decoded.
import assert from "node:assert";
import { spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const script = fileURLToPath(new URL("offered.mjs", import.meta.url));
const record = (tools) => JSON.stringify({ path: "/v1/chat/completions", body: JSON.stringify({ tools }) });
const offered = (lines, name) => {
  const log = join(mkdtempSync(join(tmpdir(), "offered-")), "calls.jsonl");
  writeFileSync(log, lines.join("\n") + "\n");
  return spawnSync("node", [script, log, name]).status;
};

test("finds a tool offered in OpenAI or Anthropic format", () => {
  const save = "mcp__petit_poucet_memory_save";
  assert.strictEqual(offered([record([{ type: "function", function: { name: save } }])], save), 0);
  assert.strictEqual(offered([record([]), record([{ name: save }])], save), 0);
});

test("finds an MCP tool omp lists in its prompt instead of the tools array", () => {
  const save = "mcp__petit_poucet_memory_save";
  const prompt = { role: "system", content: `- \`${save}\` (MCP tool "memory_save") — Create or update one short fact` };
  const line = JSON.stringify({ body: JSON.stringify({ tools: [{ type: "function", function: { name: "read" } }], messages: [prompt] }) });
  assert.strictEqual(offered([line], save), 0);
});

test("a tool absent from every call, or only named in the text, is not offered", () => {
  const save = "mcp__petit_poucet_memory_save";
  const search = { type: "function", function: { name: "mcp__petit_poucet_memory_search" } };
  assert.strictEqual(offered([record([search])], save), 1);
  const mentioned = JSON.stringify({ body: JSON.stringify({ tools: [search], input: save }) });
  assert.strictEqual(offered([mentioned], save), 1);
});

test("an unreadable or malformed log is an error, not an absent tool", () => {
  assert.strictEqual(offered(["{not json"], "mcp__petit_poucet_memory_save"), 2);
  assert.strictEqual(offered([JSON.stringify({ path: "/v1/chat/completions" })], "mcp__petit_poucet_memory_save"), 2);
  assert.strictEqual(spawnSync("node", [script, "/nonexistent/calls.jsonl", "x"]).status, 2);
});
