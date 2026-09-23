import test from "node:test";
import assert from "node:assert/strict";
import { createLegacyScheduleCheckController } from "../src/pages/rate-card/composables/legacyScheduleCheckState.ts";

function check(overrides = {}) {
  return {
    checked_at: 1_780_000_000_000,
    scan_complete: true,
    rate_card_count: 3,
    version_count: 6,
    legacy_version_count: 1,
    counts: { current: 0, future: 0, historical: 1, cancelled: 0 },
    blocking_count: 0,
    configuration_transition_ready: true,
    details: [{ rate_card_id: 1, rate_card_name: "old", rate_card_archived_at: 1, version_id: 11, version_no: 1, effective_from: 1, cancelled_at: null, classification: "HISTORICAL", bound_model_ids: [], bound_model_count: 0, rate_card_link: "/rate-card/edit/1" }],
    ...overrides,
  };
}

test("each read-only check clears the previous green result before a failed request", async () => {
  let rejectSecond;
  let calls = 0;
  const state = createLegacyScheduleCheckController(() => ++calls === 1 ? Promise.resolve(check()) : new Promise((_, reject) => { rejectSecond = reject; }));
  await state.run();
  assert.equal(state.result.value.configuration_transition_ready, true);
  const pending = state.run();
  assert.equal(state.loading.value, true);
  assert.equal(state.result.value, null, "stale readiness is hidden as soon as a new scan starts");
  rejectSecond(new Error("scan unavailable"));
  await pending;
  assert.equal(state.result.value, null);
  assert.equal(state.error.value, "scan unavailable");
  state.stop();
});

test("an incomplete or inconsistent backend response never produces ready", async () => {
  const incomplete = createLegacyScheduleCheckController(async () => check({ scan_complete: false }));
  await incomplete.run();
  assert.equal(incomplete.result.value, null);
  assert.match(incomplete.error.value, /incomplete/);
  const inconsistent = createLegacyScheduleCheckController(async () => check({ blocking_count: 1 }));
  await inconsistent.run();
  assert.equal(inconsistent.result.value, null);
  assert.match(inconsistent.error.value, /inconsistent/);
});

test("local pages retain one checked_at and all server classifications, including archived and unbound references", async () => {
  const details = Array.from({ length: 25 }, (_, index) => ({ ...check().details[0], version_id: index + 1, classification: index === 0 ? "CURRENT" : index === 1 ? "FUTURE" : index === 2 ? "CANCELLED" : "HISTORICAL" }));
  const result = check({ checked_at: 123, details, counts: { current: 1, future: 1, historical: 22, cancelled: 1 }, blocking_count: 2, configuration_transition_ready: false });
  const state = createLegacyScheduleCheckController(async () => result);
  await state.run();
  assert.equal(state.totalPages.value, 2);
  assert.equal(state.visibleDetails.value.length, 20);
  assert.equal(state.visibleDetails.value[0].classification, "CURRENT");
  state.page.value = 2;
  assert.equal(state.visibleDetails.value.length, 5);
  assert.equal(state.result.value.checked_at, 123);
  assert.equal(state.result.value.details[0].rate_card_archived_at, 1);
  assert.deepEqual(state.result.value.details[0].bound_model_ids, []);
});
