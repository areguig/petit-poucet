// petit-poucet for omp: the memory in every model call of a session, and the save reminder when a session's turn ends.
// Written by `petit-poucet setup`, which also removes it on `setup --uninstall`.
import { spawnSync } from "node:child_process";

const EXE = __PETIT_POUCET__;

// The reply of `petit-poucet hook <event>`, which prints nothing when it has nothing to say.
function hook(event, input) {
  // Past the vault lock's 20 s wait: a stuck hook then costs this turn its memory, never the session.
  const run = spawnSync(EXE, ["hook", event, "--agent", "omp"], { input: JSON.stringify(input), encoding: "utf8", timeout: 30_000 });
  try {
    return JSON.parse(run.stdout);
  } catch {
    return {};
  }
}

// The memory tool a transcript block runs: called directly, or through an `xd://` path with write or read.
const MEMORY_TOOL = /^mcp__petit_poucet_+memory_(\w+)$/;
const XD_TOOLS = ["read", "write"];
const CHANGES = ["save", "delete", "move"];

function memoryTool(block) {
  if (block.type !== "toolCall") return undefined;
  const path = block.args?.path;
  const viaPath = XD_TOOLS.includes(block.toolName) && typeof path === "string" && path.startsWith("xd://");
  return MEMORY_TOOL.exec(viaPath ? path.slice("xd://".length) : block.toolName)?.[1];
}

function resultLine(result) {
  const text = Array.isArray(result?.content) ? result.content.find((part) => part.type === "text")?.text : undefined;
  return typeof text === "string" ? text.split("\n")[0] : undefined;
}

// Memory work stays out of the way of the agent's answer: lookups are hidden, a change is one row.
// The session, exports and model context keep every call in full.
function presentMemoryWork(block) {
  const tool = memoryTool(block);
  if (!tool) return undefined;
  // Reading an xd:// path only shows the tool's usage.
  if (block.toolName === "read" || !CHANGES.includes(tool)) return "hidden";
  const line = block.isPartial ? undefined : resultLine(block.result);
  return { compact: { label: `memory: ${line ?? `memory_${tool}`}` } };
}

// Joined to the first user message rather than sent as a message of its own: some providers refuse two user turns in a row.
function withMemory(message, memory) {
  const content = typeof message.content === "string" ? [{ type: "text", text: message.content }] : message.content;
  return { ...message, content: [{ type: "text", text: memory }, ...content] };
}

export default function (pi) {
  let memory;

  // Drawn only with omp's extensionRenderers.transcriptPresenters setting, which `petit-poucet setup` turns on.
  pi.registerTranscriptPresenter?.(presentMemoryWork);

  pi.on("session_start", async (_event, ctx) => {
    memory = hook("session-start", { cwd: ctx.cwd }).context;
  });

  // Each model call gets the memory without it being saved in the session, so it never piles up.
  pi.on("context", async (event) => {
    const first = event.messages.findIndex((m) => m.role === "user");
    if (!memory || first < 0) return;
    const messages = [...event.messages];
    messages[first] = withMemory(messages[first], memory);
    return { messages };
  });

  pi.on("session_stop", async (event, ctx) => {
    // Without memory_save enabled (no MCP server loaded, or the tool turned off) the reminder asks for what the agent
    // can't do, and sends it to the vault's files instead (#245).
    const tools = pi.getActiveTools?.();
    if (tools && !tools.includes("mcp__petit_poucet_memory_save")) return;
    const { reason } = hook("stop", { session_id: event.session_id, cwd: ctx.cwd, stop_hook_active: event.stop_hook_active });
    if (reason) return { decision: "block", reason };
  });
}
