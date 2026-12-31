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

// A transcript block runs a memory tool when called directly, through an `xd://` path with write or read, or as a bash command.
const MEMORY_TOOL = /^mcp__petit_poucet_+memory_(\w+)$/;
const XD_TOOLS = ["read", "write"];
const CHANGES = ["save", "delete", "move"];
// Blank, operator or plain word: redirects, expansions, substitutions and comments match nothing.
const SHELL_TOKEN = /(?:[ \t]|\\\n)+|(;|&&|\|\||\||\n)|('[^']*'|"(?:\\[\s\S]|[^"\\$`])*"|[^ \t\n;&|<>()$`'"\\#]+)/y;

const toolName = (name) => MEMORY_TOOL.exec(name)?.[1];

// The memory tools of a command line that runs nothing else; undefined when in doubt, as omp records no other program.
function commandLineTools(command) {
  if (typeof command !== "string") return undefined;
  const tools = [];
  let commandStart = true;
  SHELL_TOKEN.lastIndex = 0;
  while (SHELL_TOKEN.lastIndex < command.length) {
    const token = SHELL_TOKEN.exec(command);
    if (!token) return undefined;
    const [, operator, word] = token;
    if (operator) commandStart = true;
    else if (word && commandStart) {
      const tool = toolName(word);
      if (!tool) return undefined;
      tools.push(tool);
      commandStart = false;
    }
  }
  return tools.length > 0 ? tools : undefined;
}

// The memory changes a bash block made or is making; undefined unless it runs only memory tools.
function bashChanges(block) {
  const tools = commandLineTools(block.args?.command);
  if (!tools) return undefined;
  if (block.isPartial) return { changes: tools.filter((tool) => CHANGES.includes(tool)), commands: tools.length };
  const ran = block.result?.details?.toolCommands;
  if (!ran?.length || !ran.every((call) => toolName(call.tool))) return undefined;
  // One row or none can't show which of several commands failed, or why.
  if (tools.length > 1 && ran.some((call) => call.exitCode !== 0)) return undefined;
  const changes = ran.filter((call) => call.mode === "execute").map((call) => toolName(call.tool));
  return { changes: changes.filter((tool) => CHANGES.includes(tool)), commands: tools.length };
}

function directChanges(block) {
  const path = block.args?.path;
  const viaPath = XD_TOOLS.includes(block.toolName) && typeof path === "string" && path.startsWith("xd://");
  const tool = toolName(viaPath ? path.slice("xd://".length) : block.toolName);
  if (!tool) return undefined;
  // Reading an xd:// path only shows the tool's usage.
  return { changes: block.toolName !== "read" && CHANGES.includes(tool) ? [tool] : [], commands: 1 };
}

function resultLine(result) {
  const text = Array.isArray(result?.content) ? result.content.find((part) => part.type === "text")?.text : undefined;
  return typeof text === "string" ? text.split("\n")[0] : undefined;
}

// Memory work stays out of the way of the agent's answer: lookups are hidden, a change is one row.
// The session, exports and model context keep every call in full.
function presentMemoryWork(block) {
  if (block.type !== "toolCall") return undefined;
  const work = block.toolName === "bash" ? bashChanges(block) : directChanges(block);
  if (!work) return undefined;
  if (work.changes.length === 0) return "hidden";
  // With several commands the output's first line may be another one's reply.
  const line = block.isPartial || work.commands > 1 ? undefined : resultLine(block.result);
  return { compact: { label: `memory: ${line ?? work.changes.map((tool) => `memory_${tool}`).join(", ")}` } };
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
