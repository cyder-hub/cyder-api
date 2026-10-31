import test from "node:test";
import assert from "node:assert/strict";
import { createAdminHomeState } from "../src/composables/adminHomeBlocks.ts";
import { ADMIN_STATISTICS_DEFINITION as definition } from "../src/services/types/adminStatistics.ts";
const tick = () => new Promise(resolve => setImmediate(resolve));
function pending() { let resolve, reject; const promise = new Promise((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; }
function harness() {
  let active = 0, max = 0, blocked = false, generation = 1;
  const calls = [];
  const read = kind => (input, signal) => { const work = pending(); active++; max = Math.max(active, max); calls.push({ kind, input, signal, work }); return work.promise.finally(() => active--); };
  const controller = createAdminHomeState({ generation: () => generation, blocked: () => blocked,
    context: signal => read("context")({}, signal), overview: signal => read("overview")({}, signal), fx: signal => read("fx")({}, signal), today: read("today"), lifetime: read("lifetime"),
  });
  controller.resume();
  return { controller, calls, of: kind => calls.filter(c => c.kind === kind), max: () => max, block: value => { blocked = value; }, generation: () => ++generation };
}
test("home shares two slots with FX while today and retained lifetime own independent results", async () => {
  const h = harness(); assert.deepEqual(h.calls.map(c => c.kind), ["overview", "fx"]);
  h.of("overview")[0].work.resolve({ definition, resources: { providers: "1" } }); await tick();
  h.of("context")[0].work.resolve({ definition, server_time_ms: 10000 }); await tick();
  assert.equal(h.of("today").length, 1); assert.equal(h.of("lifetime").length, 0);
  h.of("today")[0].work.resolve({ summary: { requests: "today" } }); await tick();
  assert.equal(h.controller.state.today.status, "success"); assert.equal(h.controller.state.overview.status, "success");
  assert.deepEqual(h.of("today")[0].input, { as_of_ms: 10000, expected_definition: definition });
  assert.deepEqual(h.of("lifetime")[0].input, h.of("today")[0].input);
  h.of("lifetime")[0].work.reject({ response: { status: 500 } }); h.of("fx")[0].work.resolve({ rate: "7" }); await tick();
  h.controller.pause(); h.controller.resume(); await tick();
  assert.equal(h.of("lifetime").length, 1); assert.equal(h.of("today").length, 1);
  h.controller.retry("lifetime"); assert.equal(h.of("lifetime").length, 2);
  h.of("lifetime")[1].work.resolve({ summary: {} }); await tick();
  assert.equal(h.max(), 2);
});
test("home cancellation cannot publish a previous account and resumes only interrupted reads", async () => {
  const h = harness(); h.of("overview")[0].work.resolve({ definition, resources: {} }); await tick();
  h.of("context")[0].work.resolve({ definition, server_time_ms: 10000 }); await tick();
  h.block(true); h.controller.pause(); assert.ok(h.of("today")[0].signal.aborted);
  h.block(false); h.controller.resume();
  h.of("today")[0].work.resolve({ id: "stale" }); h.of("fx")[0].work.resolve({ id: "stale" }); await tick();
  assert.equal(h.of("overview").length, 1); assert.equal(h.of("context").length, 1);
  assert.equal(h.controller.state.today.data, null);
  h.generation(); h.controller.clear();
  for (const kind of ["today", "fx", "lifetime"]) h.of(kind).at(-1)?.work.resolve({ id: "wrong-account" });
  await tick(); assert.equal(h.controller.state.today.data, null); assert.equal(h.controller.state.overview.data, null);
  assert.equal(h.max(), 2);
});
