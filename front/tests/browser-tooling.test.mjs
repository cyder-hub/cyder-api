import assert from "node:assert/strict";
import test from "node:test";
import { createServer } from "node:net";
import { Cdp, freePort, wait } from "./browser/helpers/cdp.mjs";

test("browser resource helpers release ports and report readiness failure", async () => {
  const port = await freePort();
  const server = createServer();
  await new Promise((resolve, reject) => { server.once("error", reject); server.listen(port, "127.0.0.1", resolve); });
  await new Promise((resolve) => server.close(resolve));
  await assert.rejects(wait(() => false, "synthetic readiness", 1), /timeout: synthetic readiness/);
});

test("CDP disconnect rejects outstanding calls without leaking pending timers", async () => {
  class Socket {
    constructor() { queueMicrotask(() => this.onopen()); }
    send() {}
    close() { this.onclose(); }
  }
  const cdp = new Cdp("ws://synthetic", "http://127.0.0.1", "/unused", Socket);
  const request = cdp.send("Page.enable");
  await cdp.ready;
  cdp.ws.close();
  await assert.rejects(request, /CDP session closed/);
  assert.equal(cdp.pending.size, 0);
  cdp.close();
});

test("CDP command errors reach their caller and remove pending calls", async () => {
  class Socket {
    constructor() { queueMicrotask(() => this.onopen()); }
    send(payload) {
      const { id } = JSON.parse(payload);
      queueMicrotask(() => this.onmessage({ data: JSON.stringify({ id, error: { message: "synthetic command failure" } }) }));
    }
    close() { this.onclose(); }
  }
  const cdp = new Cdp("ws://synthetic", "http://127.0.0.1", "/unused", Socket);
  await assert.rejects(cdp.send("Page.enable"), /synthetic command failure/);
  assert.equal(cdp.pending.size, 0);
  cdp.close();
});
