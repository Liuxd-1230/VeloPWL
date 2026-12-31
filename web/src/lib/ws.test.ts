import assert from "node:assert/strict";
import { test } from "node:test";
import type { CircuitIR } from "../types";
import { SimWsClient } from "./ws.ts";

test("discard superseded and invalidated simulations while keeping canvas messages", () => {
  let socket: FakeSocket;
  class FakeSocket {
    static OPEN = 1;
    readyState = 1;
    sent: string[] = [];
    onmessage!: (event: { data: string }) => void;
    constructor() { socket = this; }
    send(text: string) { this.sent.push(text); }
    close() {}
    reply(type: string) { this.onmessage({ data: JSON.stringify({ type }) }); }
  }
  const globals = { WebSocket: globalThis.WebSocket, window: globalThis.window, document: globalThis.document };
  Object.assign(globalThis, {
    WebSocket: FakeSocket,
    window: { location: { protocol: "http:", host: "localhost" } },
    document: { querySelector: () => null },
  });
  try {
    const events: string[] = [];
    const client = new SimWsClient(() => {}, () => events.push("result"),
      () => events.push("error"), () => events.push("sync"));
    const run = (value: number) => client.run({} as CircuitIR, { value }, true);
    run(1);
    run(2);
    run(3);
    socket!.reply("canvas_sync");
    socket!.reply("result");
    assert.deepEqual(events, ["sync"]);
    assert.deepEqual(socket!.sent.map((s) => JSON.parse(s).overrides.value), [1, 3]);
    client.invalidate();
    socket!.reply("error");
    run(4);
    socket!.reply("result");
    assert.deepEqual(events, ["sync", "result"]);
    client.dispose();
  } finally {
    Object.assign(globalThis, globals);
  }
});
