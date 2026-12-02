import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { join } from "node:path";

export const delay = (ms) => new Promise((yes) => setTimeout(yes, ms));
export async function freePort() { const server = createServer(); await new Promise((yes) => server.listen(0, "127.0.0.1", yes)); const port = server.address().port; await new Promise((yes) => server.close(yes)); return port; }
export async function wait(check, label, timeout = 20_000) {
  const until = Date.now() + timeout;
  while (Date.now() < until) { if (await check()) return; await delay(100); }
  throw new Error(`timeout: ${label}`);
}
export class Cdp {
  constructor(url, base, artifactDir, WebSocketClass = globalThis.WebSocket) {
    this.ws = new WebSocketClass(url); this.id = 0; this.pending = new Map(); this.requests = []; this.errors = []; this.base = base; this.artifactDir = artifactDir;
    this.ready = new Promise((yes, no) => { this.ws.onopen = yes; this.ws.onerror = no; });
    this.ws.onclose = () => this.rejectPending();
    this.ws.onmessage = (event) => {
      const message = JSON.parse(event.data);
      if (!message.id) {
        if (message.method === "Network.requestWillBeSent") this.requests.push({ url: message.params.request.url, method: message.params.request.method });
        if (message.method === "Runtime.exceptionThrown") this.errors.push(message.params.exceptionDetails.text);
        return;
      }
      const pending = this.pending.get(message.id); if (!pending) return; this.pending.delete(message.id); clearTimeout(pending.timer);
      message.error ? pending.reject(new Error(message.error.message)) : pending.resolve(message.result);
    };
  }
  async send(method, params = {}) { await this.ready; const id = ++this.id; const result = new Promise((yes, no) => { const timer=setTimeout(()=>{this.pending.delete(id);no(new Error(`CDP timeout: ${method}`));},30_000); this.pending.set(id, { resolve: yes, reject: no, timer }); }); this.ws.send(JSON.stringify({ id, method, params })); return result; }
  async eval(expression) { const result = await this.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true, userGesture: true }); if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text); return result.result.value; }
  async wait(expression, label) { await wait(async () => { try { return await this.eval(expression); } catch { return false; } }, label); }
  async navigate(path) { await this.send("Page.navigate", { url: this.base + path }); await this.send("Page.bringToFront"); }
  async fill(selector, value) { assert.equal(await this.eval(`(() => { const node = document.querySelector(${JSON.stringify(selector)}); if (!node) return false; const prototype = node instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype; Object.getOwnPropertyDescriptor(prototype, 'value').set.call(node, ${JSON.stringify(value)}); node.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`), true, `field ${selector}`); }
  async click(selector, text) {
    let point, previous;
    await wait(async () => {
      point = await this.eval(`(() => { const node = [...document.querySelectorAll(${JSON.stringify(selector)})].find((node) => !node.disabled && node.getClientRects().length && ${text === undefined ? "true" : `node.textContent.trim() === ${JSON.stringify(text)}`}); if (!node) return null; node.scrollIntoView({ block: 'center', behavior: 'instant' }); const r = node.getBoundingClientRect(), x = r.left+r.width/2, y = r.top+r.height/2, hit = document.elementFromPoint(x,y); return { x, y, reachable: hit === node || node.contains(hit) }; })()`);
      const stable=point?.reachable && previous?.reachable && Math.abs(point.x-previous.x)<0.5 && Math.abs(point.y-previous.y)<0.5;
      previous=point;
      return stable;
    }, `reachable control: ${text ?? selector}`, 10_000);
    delete point.reachable;
    for (const type of ["mouseMoved", "mousePressed", "mouseReleased"]) await this.send("Input.dispatchMouseEvent", { type, ...point, ...(type === "mouseMoved" ? {} : { button: "left", clickCount: 1 }) });
  }
  async select(selector, label) { await this.click(selector); await this.wait("Boolean(document.querySelector('[role=option]'))", "select options"); await this.click("[role=option]", label); }
  async login(username, password) { await this.navigate("/app/login"); await this.wait("Boolean(document.querySelector('input[autocomplete=username]'))", "login form"); await this.fill("input[autocomplete=username]", username); await this.fill("input[autocomplete=current-password]", password); await this.click("form button[type=submit]"); await this.wait("location.pathname === '/app/account'", `${username} login`); }
  async logout() { await this.click('button[aria-label="Account menu"]'); await this.wait("Boolean(document.querySelector('[role=menuitem]'))", "account menu"); await this.click("[role=menuitem]", "Log out this session"); await this.wait("location.pathname === '/app/login'", "logout"); }
  async viewport(width, height) { await this.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: width < 768 }); }
  async screenshot(name) { const result = await this.send("Page.captureScreenshot", { format: "png", captureBeyondViewport: false }); writeFileSync(join(this.artifactDir, `${name}.png`), Buffer.from(result.data, "base64")); }
  rejectPending() { for(const pending of this.pending.values()){clearTimeout(pending.timer);pending.reject(new Error("CDP session closed"));} this.pending.clear(); }
  close() { this.rejectPending(); this.ws.close(); }
}

