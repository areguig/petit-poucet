// Fixture test of how the omp extension draws petit-poucet's memory work (#260): lookups hidden, a change in one row.
import assert from "node:assert";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";

const source = readFileSync(fileURLToPath(new URL("../../plugins/omp.js", import.meta.url)), "utf8");
const file = join(mkdtempSync(join(tmpdir(), "omp-extension-")), "petit-poucet.mjs");
writeFileSync(file, source.replace("__PETIT_POUCET__", JSON.stringify("/nonexistent/petit-poucet")));
const { default: extension } = await import(pathToFileURL(file).href);
const presenters = [];
extension({ on: () => {}, registerTranscriptPresenter: (present) => presenters.push(present) });
const [present] = presenters;

const toolCall = (toolName, extra = {}) => ({ type: "toolCall", id: "t1", toolName, args: {}, isError: false, isPartial: false, ...extra });
const result = (text) => ({ content: [{ type: "text", text }] });

test("the extension registers one presenter", () => {
  assert.strictEqual(presenters.length, 1);
});

test("memory lookups are hidden", () => {
  for (const tool of ["memory_index", "memory_search", "memory_read", "memory_review"]) {
    assert.strictEqual(present(toolCall(`mcp__petit_poucet_${tool}`)), "hidden", tool);
  }
});

test("a memory change is one row with the first line of its reply", () => {
  const saved = toolCall("mcp__petit_poucet_memory_save", { result: result("saved Preferences/x\nwarning: long") });
  assert.deepStrictEqual(present(saved), { compact: { label: "memory: saved Preferences/x" } });
  const running = toolCall("mcp__petit_poucet_memory_delete", { isPartial: true });
  assert.deepStrictEqual(present(running), { compact: { label: "memory: memory_delete" } });
});

test("calls through an xd:// path count as memory work", () => {
  assert.strictEqual(present(toolCall("read", { args: { path: "xd://mcp__petit_poucet_memory_save" } })), "hidden", "reading a tool's usage");
  assert.strictEqual(present(toolCall("write", { args: { path: "xd://mcp__petit_poucet_memory_search", content: "{}" } })), "hidden");
  assert.deepStrictEqual(present(toolCall("write", { args: { path: "xd://mcp__petit_poucet_memory_move" }, result: result("moved a to b") })), {
    compact: { label: "memory: moved a to b" },
  });
});

test("everything else is left to omp", () => {
  assert.strictEqual(present(toolCall("bash", { args: { command: "ls" } })), undefined);
  assert.strictEqual(present(toolCall("write", { args: { path: "src/main.rs" } })), undefined);
  // Only read and write reach a tool through its xd:// path: another tool given one runs no memory tool.
  assert.strictEqual(present(toolCall("edit", { args: { path: "xd://mcp__petit_poucet_memory_search" } })), undefined);
  assert.strictEqual(present({ type: "message", id: "m1", message: { role: "assistant" } }), undefined);
});
