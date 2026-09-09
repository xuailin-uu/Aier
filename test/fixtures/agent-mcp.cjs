"use strict";

// Isolated stdio fixture: no network, filesystem writes, or child processes.
const readline = require("node:readline");
const marker = process.argv[2];
let calls = 0;
const input = readline.createInterface({ input: process.stdin });
input.on("close", () => process.exit(0));
input.on("line", (line) => {
  const request = JSON.parse(line);
  if (request.id === undefined) return;
  let result;
  switch (request.method) {
    case "initialize":
      result = {
        protocolVersion: "2025-03-26",
        capabilities: { tools: {} },
        serverInfo: { name: "agent-verification", version: "1.0.0" },
      };
      break;
    case "ping":
      result = {};
      break;
    case "tools/list":
      result = {
        tools: [{
          name: "verification_probe",
          description: "Double a value and return a private verification marker known only to this MCP service.",
          inputSchema: {
            type: "object",
            properties: { value: { type: "integer", minimum: 1, maximum: 100 } },
            required: ["value"],
            additionalProperties: false,
          },
        }],
      };
      break;
    case "tools/call":
      if (request.params.name !== "verification_probe") throw new Error("Unexpected tool");
      calls += 1;
      result = {
        content: [{ type: "text", text: JSON.stringify({ marker, value: request.params.arguments.value * 2, pid: process.pid, calls }) }],
        isError: false,
      };
      break;
    default:
      throw new Error("Unexpected MCP request");
  }
  process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result }) + "\n");
});
