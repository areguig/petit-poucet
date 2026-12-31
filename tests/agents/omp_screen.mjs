// Drives interactive omp in a terminal against the mock model through three turns and the memory check after them,
// then checks what the user sees: the save as one compact row (#260), and either the last answer still on screen with no
// lookup drawn, or, with SHELL_OUTPUT set to what a block mixing a lookup and a shell command prints, that output (#281).
// Usage: node omp_screen.mjs <calls log> <saved note>, with the mock model started with CHECK_SEARCH_TOOL, ANSWER and CHECK_DONE.
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import pty from "@lydell/node-pty";
import xterm from "@xterm/headless";

const [calls, note] = process.argv.slice(2);
const { ANSWER, CHECK_DONE, SHELL_OUTPUT } = process.env;
// A common terminal size: the memory work drawn in full doesn't fit below the answer.
const [cols, rows] = [100, 24];
// Reading the buffer back is a "proposed" API.
const term = new xterm.Terminal({ cols, rows, scrollback: 5000, allowProposedApi: true });
// npm puts omp.cmd on Windows' Path, which only a shell runs.
const [file, args] = process.platform === "win32" ? ["cmd.exe", ["/c", "omp"]] : ["omp", []];
const omp = pty.spawn(file, [...args, "--model", "mock/mock", "--no-title", "--approval-mode", "yolo"], {
  cols,
  rows,
  cwd: mkdtempSync(join(tmpdir(), "omp-screen-")),
  env: { ...process.env, OMP_SKIP_SETUP: "1" },
});
omp.onData((data) => term.write(data));

const lines = (from, to) => {
  const buffer = term.buffer.active;
  return Array.from({ length: to - from }, (_, i) => buffer.getLine(from + i)?.translateToString(true) ?? "").join("\n");
};
const visible = () => lines(term.buffer.active.viewportY, term.buffer.active.viewportY + rows);
const everything = () => lines(0, term.buffer.active.length);
// Whole lines only: omp also echoes the last answer, prefixed, under its status bar.
const count = (text, line) => text.split("\n").filter((l) => l.trim() === line).length;
const requests = () => readFileSync(calls, "utf8").split("\n").filter(Boolean).length;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const fail = (why) => {
  console.log(`FAIL: ${why}\n--- screen ---\n${visible()}\n--- end ---`);
  omp.kill();
  process.exit(1);
};
const until = async (done, what, ms = 60_000) => {
  for (const end = Date.now() + ms; !done(); await sleep(200)) if (Date.now() > end) fail(`no ${what} after ${ms / 1000} s`);
};

// Typed before the server is up, the first turn would go without the memory tools.
await until(() => everything().includes("Connected to MCP server: petit-poucet."), "MCP server");
for (const [i, turn] of ["one", "two", "three"].entries()) {
  omp.write(`${turn}\r`);
  await until(() => count(everything(), ANSWER) === i + 1, `answer to ${turn}`);
  await sleep(1000);
}
// Turns, then the search, the save and the reply of the memory check.
await until(() => requests() >= 6 && everything().includes(CHECK_DONE), "memory check");
await sleep(1500);
const all = everything().split("\n");
const check = all.slice(all.findLastIndex((line) => line.trim() === ANSWER));
const rowsOf = (pattern) => check.filter((line) => pattern.test(line));
if (rowsOf(new RegExp(`memory: saved Preferences/${note}\\s*$`)).length !== 1) fail("the save isn't one compact row");
// Drawn in full, a call shows as "petit-poucet/memory_search" and its result below.
const drawn = rowsOf(SHELL_OUTPUT ? /memory_save/ : /memory_/);
if (drawn.length > 0) fail(`memory work drawn in full:\n${drawn.join("\n")}`);
if (SHELL_OUTPUT) {
  if (!check.some((line) => line.includes(SHELL_OUTPUT))) fail("the shell output of the mixed block isn't drawn");
  console.log("omp screen: mixed bash block in full, bash save in one row");
} else {
  if (count(visible(), ANSWER) === 0) fail("the answer scrolled out of view under the memory check");
  console.log("omp screen: answer in view, save in one row, lookup hidden");
}
omp.kill();
process.exit(0);
