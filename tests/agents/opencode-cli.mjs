import { readFileSync, writeFileSync } from "node:fs";
import { checkCalls, requests, stopped } from "./opencode-stop.mjs";

const [log, home, answer, count, firstThree] = process.argv.slice(2);
const events = readFileSync(answer, "utf8").trim().split("\n").map((line) => JSON.parse(line));
await stopped(home, events[0].sessionID, Number(count));
const calls = requests(log);
if (firstThree) {
  const primary = calls.filter((call) => call.tools?.length).slice(0, 3);
  writeFileSync(firstThree, primary.map((body) => JSON.stringify({ body: JSON.stringify(body) })).join("\n"));
}
const expected = [["one", false], ["two", false], ["three", false], ["four", true], ["five", false]];
process.exitCode = checkCalls(calls, expected.slice(0, Number(count)), `CLI after turn ${count}`) ? 0 : 1;
