import test from "node:test";
import assert from "node:assert/strict";
import { createClientPerformanceCollector, performanceOperation, CLIENT_QUEUE_ITEMS,
  CLIENT_QUEUE_BYTES } from "../src/services/performanceState.ts";

const settle = () => new Promise(resolve => setImmediate(resolve));
function fixture(send) {
  let now = 0, sequence = 0;
  const timers = new Map(), uploads = [], diagnostics = [];
  const collector = createClientPerformanceCollector({
    now: () => now,
    uuid: () => `00000000-0000-4000-8000-${String(++sequence).padStart(12,"0")}`,
    schedule(callback, delay) { assert.equal(delay,5000); const id = ++sequence; timers.set(id, callback); return id; },
    cancel(id) { timers.delete(id); },
    async send(batch, signal) { uploads.push({ batch, signal }); return send ? send(batch, signal)
      : { enabled:true, accepted:batch.events.length, dropped:0 }; },
    diagnostic: metadata => diagnostics.push(metadata),
  });
  collector.configure({ enabled:true, slow_request_ms:1000 },0);
  const sample = (url="/api/me/statistics/usage?filter=PRIVATE_FILTER") => {
    const attempt = collector.beginHttp(url);
    now += 10;
    collector.finishHttp(attempt,200,"PRIVATE_HEADER");
    return attempt;
  };
  return { collector, uploads, diagnostics, timers, sample, setNow(value) { now=value; },
    fire() { for (const [id, callback] of [...timers]) { timers.delete(id); callback(); } } };
}

test("ordinary calls upload after five seconds or twenty samples and keep only closed fields", async () => {
  const f = fixture(); f.sample();
  assert.equal(f.uploads.length,0); assert.equal(f.timers.size,1);
  f.fire(); await settle(); assert.equal(f.uploads.length,1);
  for (let i=0;i<20;i++) f.sample();
  await settle(); assert.equal(f.uploads.length,2); assert.equal(f.uploads[1].batch.events.length,20);
  const text = JSON.stringify(f.uploads.map(upload => upload.batch));
  assert.equal(text.includes("PRIVATE_FILTER"),false); assert.equal(text.includes("PRIVATE_HEADER"),false);
  assert.equal(f.uploads[0].batch.events[0].server_correlation_id,null);
  for (const url of ["/api/me/performance-events","/api/auth/access","/api/admin/performance-logs/export","/ai/responses"]) {
    assert.equal(performanceOperation(url),null);
  }
});

test("authentication retries have distinct calls with one operation and real response linkage", async () => {
  const f = fixture();
  const first = f.collector.beginHttp("/api/admin/statistics/usage");
  f.setNow(20); f.collector.finishHttp(first,401);
  const second = f.collector.beginHttp("/api/admin/statistics/usage",first.parent);
  f.setNow(50); const server="10000000-0000-4000-8000-000000000001";
  f.collector.finishHttp(second,200,server);
  await f.collector.flush();
  const [a,b] = f.uploads[0].batch.events;
  assert.notEqual(a.correlation_id,b.correlation_id); assert.equal(a.parent_id,b.parent_id);
  assert.equal(a.duration_us,20000); assert.equal(b.duration_us,30000);
  assert.equal(a.outcome,"REJECTED"); assert.equal(b.server_correlation_id,server);
});

test("buffer and uploader ownership remain bounded and upload failures never retry the failed payload", async () => {
  let release;
  const blocked = new Promise(resolve => { release=resolve; });
  const f = fixture(() => blocked);
  for (let i=0;i<150;i++) f.sample();
  assert.equal(f.collector.snapshot().queued,CLIENT_QUEUE_ITEMS);
  assert.ok(f.collector.snapshot().bytes<=CLIENT_QUEUE_BYTES);
  assert.equal(f.collector.snapshot().lost,30);
  assert.equal(f.uploads.length,1);
  release({ enabled:true,accepted:20,dropped:0 }); await settle();
  f.fire(); await settle();
  assert.equal(f.uploads[1].batch.dropped,30);
  const failed = fixture(() => Promise.reject(new Error("PRIVATE_ERROR")));
  failed.sample(); await failed.collector.flush();
  assert.equal(failed.collector.snapshot().lost,1); assert.equal(failed.timers.size,0);
  failed.fire(); await settle(); assert.equal(failed.uploads.length,1);
  failed.sample(); failed.fire(); await settle();
  assert.equal(failed.uploads.length,2); assert.equal(failed.uploads[1].batch.dropped,1);
  assert.equal(failed.uploads[1].batch.dropped_unconfirmed,true,"failed receipt does not prove absence of server delivery");
  assert.equal(failed.uploads[1].batch.events.length,1);
});

test("account change aborts uploads, discards old measurements and isolates late receipts", async () => {
  let release;
  const f = fixture(() => new Promise(resolve => { release=resolve; }));
  const stale = f.sample(); const pending = f.collector.flush();
  f.collector.reset(1); assert.equal(f.uploads[0].signal.aborted,true);
  f.collector.configure({enabled:true,slow_request_ms:1000},1);
  release({enabled:false,accepted:0,dropped:1}); await pending; await settle();
  f.collector.finishHttp(stale,200); assert.equal(f.collector.snapshot().queued,0);
  assert.equal(f.collector.snapshot().lost,0); assert.equal(f.collector.snapshot().enabled,true);
  f.sample(); assert.equal(f.collector.snapshot().queued,1);
  f.collector.configure({enabled:false,slow_request_ms:1000},1);
  assert.equal(f.collector.beginHttp("/api/me/statistics/usage"),null);
  assert.equal(f.collector.snapshot().queued,0); assert.equal(f.timers.size,0);
});

test("cancelled, timed out and slow browser calls use fixed outcomes and bounded diagnostics", async () => {
  const f = fixture(); let call=f.collector.beginHttp("/api/me/statistics/usage");
  f.setNow(2000); f.collector.finishHttp(call,undefined,undefined,true);
  call=f.collector.beginHttp("/api/me/statistics/usage"); f.setNow(4000);
  f.collector.finishHttp(call,504); assert.equal(f.diagnostics.length,1);
  f.setNow(63000); call=f.collector.beginHttp("/api/me/statistics/usage");
  f.setNow(65000); f.collector.finishHttp(call,429);
  await f.collector.flush();
  assert.deepEqual(f.uploads[0].batch.events.map(event=>event.outcome),["CANCELLED","TIMEOUT","BUSY"]);
  assert.equal(f.diagnostics.length,2);
  call=f.collector.beginHttp("/api/me/statistics/usage");
  f.collector.finishHttp(call,undefined,undefined,false,true); await f.collector.flush();
  assert.equal(f.uploads[1].batch.events[0].outcome,"TIMEOUT","transport timeouts have a real closed category");
});
