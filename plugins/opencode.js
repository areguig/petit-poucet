// petit-poucet for OpenCode: session memory and a save reminder in the next user turn.
// Written by `petit-poucet setup`, which also removes it on `setup --uninstall`.
import { spawnSync } from "node:child_process";

const EXE = __PETIT_POUCET__;
const PROMPT_ID = "petit-poucet.prompt-id";
const ENDED = ["succeeded", "failed", "interrupted"].map((outcome) => `session.execution.${outcome}`);

// The reply of `petit-poucet hook <event>`, which prints nothing when it has nothing to say.
function hook(event, input) {
  // Past the vault lock's 20 s wait: a stuck hook then costs this turn its memory, never the session.
  const run = spawnSync(EXE, ["hook", event, "--agent", "opencode"], { input: JSON.stringify(input), encoding: "utf8", timeout: 30_000 });
  try {
    return JSON.parse(run.stdout);
  } catch {
    return {};
  }
}

export default {
  id: "petit-poucet",
  async setup(ctx) {
    // The sessions this instance serves, with their folder and memory: OpenCode loads one instance per folder it has open.
    const sessions = new Map();
    await ctx.session.hook("prompt", (event) => {
      event.metadata = { ...event.metadata, [PROMPT_ID]: event.messageID };
    });

    await ctx.session.hook("context", async (event) => {
      if (!sessions.has(event.sessionID)) {
        const { location, parentID } = await ctx.session.get({ sessionID: event.sessionID });
        const cwd = location.directory;
        sessions.set(event.sessionID, {
          cwd,
          parentID,
          context: hook("session-start", { session_id: event.sessionID, cwd }).context,
        });
      }
      const session = sessions.get(event.sessionID);
      if (session.context) event.system.push({ type: "text", text: session.context });

      // The context hook is for primary calls; synthetic input can wake the same session without a new prompt.
      const user = event.messages.findLast((message) => message.role === "user" && message.metadata?.[PROMPT_ID]);
      const prompt = user?.metadata[PROMPT_ID];
      if (session.parentID) return;
      if (prompt && prompt !== session.prompt) {
        session.prompt = prompt;
        // A message sent while the agent works joins the running execution, which keeps its reminder.
        session.current = session.reminder ?? session.current;
        delete session.reminder;
      }
      if (session.current) event.system.push({ type: "text", text: session.current });
    });

    const abort = new AbortController();
    (async () => {
      for await (const event of ctx.event.subscribe({ signal: abort.signal })) {
        if (!ENDED.includes(event.type)) continue;
        const sessionID = event.data.sessionID;
        const session = sessions.get(sessionID);
        delete session?.current;
        if (event.type !== "session.execution.succeeded") continue;
        if (!session?.prompt || session.prompt === session.stoppedPrompt) continue;

        session.stoppedPrompt = session.prompt;
        session.reminder = hook("stop", { session_id: sessionID, cwd: session.cwd }).reason;
      }
    })();
    return () => abort.abort();
  },
};
