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

const bash = (command, ran, text = "") =>
  toolCall("bash", {
    args: { command },
    result: { content: [{ type: "text", text }], details: { toolCommands: ran.map(([tool, mode = "execute", exitCode = 0]) => ({ tool: `mcp__petit_poucet_${tool}`, mode, exitCode })) } },
  });

test("memory lookups and --help run through bash are hidden", () => {
  const search = `mcp__petit_poucet_memory_search --query 'a; b | c' --project-dir "/tmp/x"`;
  assert.strictEqual(present(bash(search, [["memory_search"]])), "hidden");
  const lines = "mcp__petit_poucet_memory_index \\\n  --page 2\nmcp__petit_poucet_memory_read --path x && mcp__petit_poucet_memory_review | mcp__petit_poucet_memory_search -";
  assert.strictEqual(present(bash(lines, [["memory_index"], ["memory_read"], ["memory_review"], ["memory_search"]])), "hidden");
  assert.strictEqual(present(bash("mcp__petit_poucet_memory_save --help", [["memory_save", "help"]])), "hidden");
});

test("a memory change run through bash is one row", () => {
  const saved = bash("mcp__petit_poucet_memory_save --title x", [["memory_save"]], "saved Preferences/x\nwarning: long");
  assert.deepStrictEqual(present(saved), { compact: { label: "memory: saved Preferences/x" } });
  const running = toolCall("bash", { args: { command: "mcp__petit_poucet_memory_move a b" }, isPartial: true });
  assert.deepStrictEqual(present(running), { compact: { label: "memory: memory_move" } });
  // The output starts with the search's reply, not the save's.
  const both = bash("mcp__petit_poucet_memory_search --query x && mcp__petit_poucet_memory_save --title x", [["memory_search"], ["memory_save"]], "no match");
  assert.deepStrictEqual(present(both), { compact: { label: "memory: memory_save" } });
});

const failingSave = "mcp__petit_poucet_memory_save --title x";
const lookup = "mcp__petit_poucet_memory_search --query x";

test("a failed bash save followed by a search keeps the full card", () => {
  assert.strictEqual(present(bash(`${failingSave}; ${lookup}`, [["memory_save", "execute", 1], ["memory_search"]])), undefined);
});

test("a failed bash save that stops the line keeps the full card", () => {
  // The search never ran, so only the save is recorded.
  assert.strictEqual(present(bash(`${failingSave} && ${lookup}`, [["memory_save", "execute", 1]])), undefined);
});

test("a failed bash lookup among several keeps the full card", () => {
  assert.strictEqual(present(bash(`${lookup}; ${lookup}`, [["memory_search", "execute", 1], ["memory_search"]])), undefined);
});

test("a single failed bash save is one row with its error", () => {
  const failed = bash(failingSave, [["memory_save", "execute", 1]], "error: title is required");
  assert.deepStrictEqual(present(failed), { compact: { label: "memory: error: title is required" } });
});

test("a bash call that may run anything else stays in full", () => {
  // omp records only the tool commands of a block, so its list doesn't show the other programs.
  const search = "mcp__petit_poucet_memory_search --query x";
  for (const rest of ["; printf hi", "\nprintf hi", " && ls", " | head", " > out", " & ls", ' --query "$(ls)"', " --query `ls`", " # note\nls"]) {
    assert.strictEqual(present(bash(search + rest, [["memory_search"]])), undefined, rest);
  }
  assert.strictEqual(present(bash(`A=1 ${search}`, [["memory_search"]])), undefined);
  // Nothing recorded: the line never ran as tool commands, e.g. it was refused.
  assert.strictEqual(present(bash(search, [])), undefined);
});

test("everything else is left to omp", () => {
  assert.strictEqual(present(toolCall("bash", { args: { command: "ls" } })), undefined);
  assert.strictEqual(present(toolCall("write", { args: { path: "src/main.rs" } })), undefined);
  // Only read and write reach a tool through its xd:// path: another tool given one runs no memory tool.
  assert.strictEqual(present(toolCall("edit", { args: { path: "xd://mcp__petit_poucet_memory_search" } })), undefined);
  assert.strictEqual(present({ type: "message", id: "m1", message: { role: "assistant" } }), undefined);
});
