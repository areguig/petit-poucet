// The OpenCode save reminder lasts the whole user turn that carries it, and never a later one (#302).
import assert from "node:assert";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { setImmediate as settled } from "node:timers/promises";
import { fileURLToPath, pathToFileURL } from "node:url";

const source = join(dirname(fileURLToPath(import.meta.url)), "../../plugins/opencode.js");

// The plugin's binary is node itself, run in a folder whose "hook" script replies: `<exe> hook <event>` runs it.
// Only the first stop is due.
const HOOK = `const fs = require("node:fs");
if (process.argv[2] === "stop" && !fs.existsSync("stopped")) {
  fs.writeFileSync("stopped", "");
  console.log(JSON.stringify({ reason: "Memory check" }));
}
`;

async function start(t) {
  const dir = mkdtempSync(join(tmpdir(), "reminder-"));
  writeFileSync(join(dir, "hook"), HOOK);
  const plugin = join(dir, "plugin.mjs");
  writeFileSync(plugin, readFileSync(source, "utf8").replace("__PETIT_POUCET__", JSON.stringify(process.execPath)));
  const previous = process.cwd();
  process.chdir(dir);
  t.after(() => process.chdir(previous));

  const hooks = {};
  let publish;
  const ctx = {
    session: {
      hook: async (name, f) => (hooks[name] = f),
      get: async () => ({ location: { directory: dir } }),
    },
    event: {
      subscribe: async function* () {
        for (;;) yield await new Promise((resolve) => (publish = resolve));
      },
    },
  };
  await (await import(pathToFileURL(plugin).href)).default.setup(ctx);

  return {
    prompt(messageID) {
      const event = { messageID };
      hooks.prompt(event);
      return { role: "user", metadata: event.metadata };
    },
    // Whether a model call with this history carries the reminder.
    async call(...messages) {
      const event = { sessionID: "session", system: [], messages };
      await hooks.context(event);
      return event.system.filter((part) => part.text === "Memory check").length;
    },
    async end(outcome) {
      publish({ type: `session.execution.${outcome}`, data: { sessionID: "session" } });
      await settled();
    },
  };
}

test("every call of the next user turn carries the reminder, and none after it succeeds", async (t) => {
  const session = await start(t);
  const one = session.prompt("one");
  assert.strictEqual(await session.call(one), 0);
  await session.end("succeeded");

  const two = session.prompt("two");
  assert.strictEqual(await session.call(one, two), 1);
  assert.strictEqual(await session.call(one, two), 1, "tool loop");
  assert.strictEqual(await session.call(), 1, "history without the prompt");
  await session.end("succeeded");
  assert.strictEqual(await session.call(one, two), 0, "woken without a new prompt");
});

test("a message sent during the turn keeps the reminder", async (t) => {
  const session = await start(t);
  const one = session.prompt("one");
  await session.call(one);
  await session.end("succeeded");

  const two = session.prompt("two");
  assert.strictEqual(await session.call(one, two), 1);
  const followUp = session.prompt("follow-up");
  assert.strictEqual(await session.call(one, two, followUp), 1);
});

for (const outcome of ["failed", "interrupted"]) {
  test(`a turn that ends ${outcome} takes its reminder with it`, async (t) => {
    const session = await start(t);
    const one = session.prompt("one");
    await session.call(one);
    await session.end("succeeded");

    const two = session.prompt("two");
    assert.strictEqual(await session.call(one, two), 1);
    await session.end(outcome);
    const three = session.prompt("three");
    assert.strictEqual(await session.call(one, two, three), 0);
  });
}
