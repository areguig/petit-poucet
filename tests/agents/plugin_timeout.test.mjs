// A hook that never answers must cost the omp and OpenCode plugins one turn's memory, not the session (#231).
import assert from "node:assert";
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";

const plugins = join(dirname(fileURLToPath(import.meta.url)), "../../plugins");

// Each plugin's session-start handler, given the session it would see.
const DRIVERS = {
  omp: `const handlers = {};
    (await import(plugin)).default({ on: (event, f) => (handlers[event] = f), registerTranscriptPresenter() {}, getAllTools: () => [] });
    await handlers.session_start({}, { cwd: process.cwd() });`,
  opencode: `let context;
    const ctx = {
      session: { hook: async (_name, f) => (context = f), get: async () => ({ location: { directory: process.cwd() } }), prompt: async () => {} },
      event: { subscribe: async function* () {} },
    };
    await (await import(plugin)).default.setup(ctx);
    await context({ sessionID: "stuck", system: [], messages: [] });`,
};

// The plugin's binary is node itself, run in a folder whose "hook" script never ends: `<exe> hook …` then runs it.
const run = (agent) => {
  const dir = mkdtempSync(join(tmpdir(), `stuck-hook-${agent}-`));
  writeFileSync(join(dir, "hook"), "setTimeout(() => {}, 600_000);\n");
  const plugin = join(dir, "plugin.mjs");
  const source = readFileSync(join(plugins, `${agent}.js`), "utf8");
  writeFileSync(plugin, source.replace("__PETIT_POUCET__", JSON.stringify(process.execPath)));
  const code = `const plugin = ${JSON.stringify(pathToFileURL(plugin).href)};\n${DRIVERS[agent]}\nprocess.exit(0);`;
  const started = Date.now();
  return new Promise((resolve) => {
    const child = spawn(process.execPath, ["--input-type=module", "-e", code], { cwd: dir, stdio: "inherit" });
    const kill = setTimeout(() => child.kill(), 50_000);
    child.on("exit", (status) => {
      clearTimeout(kill);
      resolve({ status, seconds: (Date.now() - started) / 1000 });
    });
  });
};

test("the omp and OpenCode plugins give up on a hook that never answers", { timeout: 60_000 }, async () => {
  const [omp, opencode] = await Promise.all([run("omp"), run("opencode")]);
  for (const [agent, { status, seconds }] of Object.entries({ omp, opencode })) {
    assert.strictEqual(status, 0, `${agent}: stopped after ${seconds} s`);
    assert.ok(seconds < 40, `${agent}: ${seconds} s`);
  }
});
