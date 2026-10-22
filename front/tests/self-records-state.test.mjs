import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { recordConsumptionText, recordOptionLabel, recordTimeBounds } from "../src/pages/account-record/recordState.ts";

test("historical model filters identify the retained provider and model", () => {
  assert.equal(recordOptionLabel({ kind: "PHYSICAL", name: "old-public", provider_name: "Old channel" }), "Old channel / old-public");
  assert.equal(recordOptionLabel({ kind: "LOGICAL", name: "old-logical", provider_name: null }), "old-logical");
});

test("date drafts become UTC millisecond bounds only on valid apply", () => {
  const start = "2026-09-28T23:55";
  const end = "2026-09-29T00:05";
  assert.deepEqual(recordTimeBounds(start, end), {
    received_at_from: new Date(start).getTime(),
    received_at_to: new Date(end).getTime(),
  });
  assert.equal(recordTimeBounds(end, start), null);
  assert.equal(recordTimeBounds(start, start), null);
  assert.deepEqual(recordTimeBounds("", ""), { received_at_from: undefined, received_at_to: undefined });
});

test("actual debit preserves zero, unknown, and unsettled states", () => {
  assert.equal(recordConsumptionText({ state: "ZERO", currency: "USD", amount: "0" }), "USD 0");
  assert.equal(recordConsumptionText({ state: "DEBITED", currency: "CNY", amount: "0.000000000001" }), "CNY 0.000000000001");
  assert.equal(recordConsumptionText({ state: "UNSETTLED", currency: "USD", amount: "0" }), "USD 0");
  assert.equal(recordConsumptionText({ state: "NOT_CHARGED", currency: null, amount: "0" }), "0");
  assert.equal(recordConsumptionText({ state: "UNKNOWN", currency: null, amount: null }), "UNKNOWN");
  assert.equal(recordConsumptionText({ state: "UNSETTLED", currency: "USD", amount: null }), "UNSETTLED");
});

test("personal records use only the self DTO and preserve scoped cursor/detail state", async () => {
  const [service, page, router] = await Promise.all([
    readFile(new URL("../src/services/selfRecords.ts", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/account-record/SelfRecordPage.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/router/index.ts", import.meta.url), "utf8"),
  ]);
  assert.match(service, /\/api\/me\/request-records/);
  assert.doesNotMatch(service + page, /\/api\/admin|@\/services\/records|payload|downloadManagerArtifact/i);
  assert.match(page, /record\.key_mask/);
  assert.match(page, /detail\.summary\.key_mask/);
  assert.doesNotMatch(page, /provider_credential|provider_api_key|api_key_version_id/);
  assert.match(page, /onAccountScopeChange\(clearScope\)/);
  assert.match(page, /loadedPages\.value\[page\.value - 1\] = data/);
  assert.match(page, /detailRequest\?\.abort\(\)/);
  assert.match(page, /recordTimeBounds\(draftFrom\.value, draftTo\.value\)/);
  assert.match(router, /path: "records"[\s\S]*account-record\/SelfRecordPage\.vue/);
});
