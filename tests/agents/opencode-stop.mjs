import { readFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

export async function stopped(home, sessionID, count) {
  const file = join(home, ".cache", "petit-poucet", "stops", sessionID);
  const deadline = Date.now() + 20_000;
  while (Date.now() < deadline) {
    try {
      if (Number(readFileSync(file, "utf8")) === count) {
        // The counter is written before the hook returns. Watch for work dispatched after its reply.
        if (count === 3) await delay(750);
        return;
      }
    } catch (error) {
      if (error.code !== "ENOENT") throw error;
    }
    await delay(50);
  }
  throw new Error(`OpenCode stop hook did not reach count ${count}`);
}

export function requests(log) {
  return readFileSync(log, "utf8").trim().split("\n").filter(Boolean).map((line) => JSON.parse(JSON.parse(line).body));
}

export function checkCalls(calls, expected, label) {
  const turns = calls.filter((call) => call.tools?.length);
  const actual = turns.map((call) => {
    const content = call.messages.findLast((message) => message.role === "user")?.content;
    const user = Array.isArray(content) ? content.map((part) => part.text ?? "").join("") : content;
    const reminders = call.messages.filter((message) => JSON.stringify(message.content).includes("Memory check"));
    // The reminder can only appear in the system context, once.
    const context = reminders.length === 1 && reminders[0].role === "system" &&
      JSON.stringify(reminders[0].content).split("Memory check").length === 2;
    return [user, reminders.length === 0 ? false : context ? true : "outside system context"];
  });
  const auxiliaryReminder = calls.some((call) => !call.tools?.length && JSON.stringify(call.messages).includes("Memory check"));
  const ok = !auxiliaryReminder && JSON.stringify(actual) === JSON.stringify(expected);
  if (!ok) {
    console.error(`FAIL: ${label}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual.map(([user, reminder]) =>
      [typeof user === "string" && user.length < 60 ? user : "<other user message>", reminder]))}`);
    if (auxiliaryReminder) console.error("FAIL: reminder reached an auxiliary model request");
  }
  return ok;
}
