// A tiny stand-in for "process-manager.exe --mcp", for the client tests.
import { createInterface } from "node:readline";

const send = (o) => process.stdout.write(JSON.stringify(o) + "\n");
const text = (v, isError = false) => ({ content: [{ type: "text", text: typeof v === "string" ? v : JSON.stringify(v) }], isError });
const rl = createInterface({ input: process.stdin });
let asked = false;
rl.on("line", (line) => {
  let m;
  try { m = JSON.parse(line); } catch { return; }
  if (m.method === "initialize") {
    send({ jsonrpc: "2.0", id: m.id, result: { protocolVersion: "2025-06-18", capabilities: { tools: {} }, serverInfo: { name: "mock", version: "0" } } });
  } else if (m.method === "tools/call") {
    const { name, arguments: a } = m.params;
    if (name === "echo") send({ jsonrpc: "2.0", id: m.id, result: text({ echoed: a }) });
    else if (name === "fail") send({ jsonrpc: "2.0", id: m.id, result: text({ error: "that did not work" }, true) });
    else if (name === "plain") send({ jsonrpc: "2.0", id: m.id, result: text("just words") });
    else if (name === "slow") setTimeout(() => send({ jsonrpc: "2.0", id: m.id, result: text({ late: true }) }), 3000);
    else if (name === "crash") process.exit(3);
    else if (name === "ask") {
      // a request from the server to the client: the client must answer (with an error), then we answer the call
      if (!asked) { asked = true; send({ jsonrpc: "2.0", id: "srv-1", method: "elicitation/create", params: {} }); }
      setTimeout(() => send({ jsonrpc: "2.0", id: m.id, result: text({ asked: true }) }), 50);
    } else send({ jsonrpc: "2.0", id: m.id, error: { code: -32602, message: "Unknown tool: " + name } });
  } else if (m.id !== undefined && m.method) {
    send({ jsonrpc: "2.0", id: m.id, result: {} });
  }
});
