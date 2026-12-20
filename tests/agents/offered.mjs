// Exits 0 when a recorded model call offers a tool of exactly this name, 1 when none does, 2 when the log can't be read.
// Usage: node offered.mjs <log file> <tool name>
import { readFileSync } from "node:fs";

const [log, name] = process.argv.slice(2);
// In the tools array (OpenAI or Anthropic format), or in omp's prompt list of MCP tools, which stay out of that array.
const offers = (body) => {
  const request = JSON.parse(body);
  const named = (request.tools ?? []).some((tool) => (tool.function?.name ?? tool.name) === name);
  return named || JSON.stringify(request).includes(`\`${name}\` (MCP tool `);
};
let offered;
try {
  offered = readFileSync(log, "utf8")
    .split("\n")
    .filter(Boolean)
    .some((line) => offers(JSON.parse(line).body));
} catch (error) {
  console.error(`offered.mjs: ${log}: ${error.message}`);
  process.exit(2);
}
process.exit(offered ? 0 : 1);
