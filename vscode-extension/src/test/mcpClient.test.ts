import { test } from "node:test";
import * as assert from "node:assert/strict";
import * as path from "node:path";
import { McpClient } from "../mcpClient";
import { ToolError } from "../model";

const mock = path.join(__dirname, "..", "..", "test-fixtures", "mock-server.mjs");
const make = (timeoutMs?: number) => new McpClient({ command: process.execPath, args: [mock], timeoutMs });

test("handshake and tool calls (data, tool errors, plain text)", async () => {
  const c = make();
  try {
    assert.deepEqual(await c.callTool("echo", { x: 1 }), { echoed: { x: 1 } });
    await assert.rejects(c.callTool("fail"), (e: unknown) => e instanceof ToolError && e.message === "that did not work");
    assert.equal(await c.callTool("plain"), "just words");
    await assert.rejects(c.callTool("nope"), /Unknown tool/);
    const [a, b] = await Promise.all([c.callTool("echo", { n: 1 }), c.callTool("echo", { n: 2 })]);
    assert.deepEqual([a, b], [{ echoed: { n: 1 } }, { echoed: { n: 2 } }]);
  } finally {
    c.dispose();
  }
});

test("a request from the server is answered, and the call still finishes", async () => {
  const c = make();
  try {
    assert.deepEqual(await c.callTool("ask"), { asked: true });
  } finally {
    c.dispose();
  }
});

test("a timeout rejects without killing the client", async () => {
  const c = make(300);
  try {
    await assert.rejects(c.callTool("slow"), /timed out/);
    assert.deepEqual(await c.callTool("echo", { ok: true }), { echoed: { ok: true } });
  } finally {
    c.dispose();
  }
});

test("a crash fails the call, and the next call starts the program again", async () => {
  const c = make();
  try {
    await assert.rejects(c.callTool("crash"), /stopped/);
    assert.deepEqual(await c.callTool("echo", { again: true }), { echoed: { again: true } });
  } finally {
    c.dispose();
  }
});

test("a program that cannot start gives a clear error", async () => {
  const c = new McpClient({ command: path.join(__dirname, "does-not-exist.exe"), args: ["--mcp"] });
  await assert.rejects(c.callTool("echo"), /could not start/);
  c.dispose();
  await assert.rejects(c.callTool("echo"), /shut down/);
});
