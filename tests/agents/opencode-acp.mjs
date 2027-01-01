import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { checkCalls, requests, stopped } from "./opencode-stop.mjs";

const [log, home] = process.argv.slice(2);
const acp = spawn("opencode", ["acp"], {
  shell: process.platform === "win32",
  stdio: ["pipe", "pipe", "inherit"],
});
const pending = new Map();
const updates = [];
let nextID = 0;
const send = (message) => acp.stdin.write(JSON.stringify({ jsonrpc: "2.0", ...message }) + "\n");
const lines = createInterface({ input: acp.stdout });
lines.on("line", (line) => {
  const message = JSON.parse(line);
  if (message.method === "session/request_permission") {
    const option = message.params.options.find((item) => item.kind === "allow_once");
    send({ id: message.id, result: { outcome: { outcome: "selected", optionId: option.optionId } } });
  } else if (message.method === "session/update") {
    updates.push(message.params);
  } else if (pending.has(message.id)) {
    pending.get(message.id)(message);
  }
});

const request = (method, params) => new Promise((resolve, reject) => {
  const id = ++nextID;
  const timer = setTimeout(() => {
    pending.delete(id);
    reject(new Error(`ACP ${method} timed out`));
  }, 30_000);
  pending.set(id, ({ result, error }) => {
    clearTimeout(timer);
    pending.delete(id);
    if (error) reject(new Error(`ACP ${method} failed: ${error.message}`));
    else resolve(result);
  });
  send({ id, method, params });
});

const chunks = (sessionId, since) => updates.slice(since).filter((event) =>
  event.sessionId === sessionId && event.update.sessionUpdate === "agent_message_chunk");
const workspace = { cwd: process.cwd(), mcpServers: [] };
const newSession = () => request("session/new", workspace);
const textOf = (updates) => updates.map(({ update }) => update.content.text).join("");
const sendPrompt = (sessionId, text) =>
  request("session/prompt", { sessionId, prompt: [{ type: "text", text }] });

try {
  await request("initialize", { protocolVersion: 1, clientCapabilities: {} });
  const { sessionId } = await newSession();
  const prompt = async (id, text) => {
    const from = updates.length;
    const result = await sendPrompt(id, text);
    const output = textOf(chunks(id, from));
    if (result.stopReason !== "end_turn" || output !== "ok") {
      throw new Error("ACP prompt did not receive the mock answer");
    }
  };

  const start = requests(log).length;
  const captured = () => requests(log).slice(start);
  const turns = [["acp-one", false], ["acp-two", false], ["acp-three", false]];
  for (const [text] of turns) await prompt(sessionId, text);
  const afterThird = updates.length;
  await stopped(home, sessionId, 3);

  // Let the same OpenCode instance do work in another session while the first is idle.
  const other = await newSession();
  await prompt(other.sessionId, "acp-other");
  await stopped(home, other.sessionId, 1);
  const unsolicited = chunks(sessionId, afterThird).length;
  const beforeReplay = updates.length;
  await request("session/load", { ...workspace, sessionId });
  if (unsolicited || textOf(chunks(sessionId, beforeReplay)) !== "okokok") {
    console.error("FAIL: ACP streamed or replayed unsolicited assistant output after the third answer");
    process.exitCode = 1;
  }
  turns.push(["acp-other", false]);
  if (!checkCalls(captured(), turns, "ACP after the third answer and the other session")) process.exitCode = 1;

  await prompt(sessionId, "petit-poucet-save");
  await stopped(home, sessionId, 4);
  await prompt(sessionId, "acp-five");
  await stopped(home, sessionId, 5);
  turns.push(["petit-poucet-save", true], ["petit-poucet-save", true], ["acp-five", false]);
  if (!checkCalls(captured(), turns, "ACP reminder, tool loop and subsequent turn")) process.exitCode = 1;
} finally {
  lines.close();
  acp.stdin.end();
}
