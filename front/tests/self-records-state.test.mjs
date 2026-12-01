import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { recordConsumptionText, recordDisplayModelName, recordOptionLabel, recordTimeBounds, recordModelGroups, recordModelSelection, recordDateTimePart, recordDateTimeChange, recordDecimalText, recordTokenText, recordKeyText, recordSecondsText, recordSpeedText, recordCacheText } from "../src/pages/account-record/recordState.ts";
import { personalBillingRows, walletPrice, hasPricingAdjustment } from "../src/pages/account-record/billingPresentation.ts";

test("recordDisplayModelName separates direct provider prefixes while preserving logical names and derived suffixes", () => {
  assert.equal(recordDisplayModelName({ provider_name: "OpenAI", requested_model_name: "openai/gpt-4o", physical_model_name: "gpt-4o", logical_model_name: null }), "gpt-4o");
  assert.equal(recordDisplayModelName({ provider_name: "OpenRouter", requested_model_name: "openrouter/anthropic/claude-3.5-sonnet", physical_model_name: "anthropic/claude-3.5-sonnet", logical_model_name: null }), "anthropic/claude-3.5-sonnet");
  assert.equal(recordDisplayModelName({ provider_name: "OpenAI", requested_model_name: "openai/gpt-4o-fast", physical_model_name: "gpt-4o", logical_model_name: null }), "gpt-4o-fast");
  assert.equal(recordDisplayModelName({ provider_name: "OpenAI", requested_model_name: "smart-chat", physical_model_name: "gpt-4o", logical_model_name: "smart-chat" }), "smart-chat");
  assert.equal(recordDisplayModelName({ provider_name: null, requested_model_name: "missing/model", physical_model_name: null, logical_model_name: null }), "missing/model");
  assert.equal(recordDisplayModelName({ provider_name: null, requested_model_name: null, physical_model_name: null, logical_model_name: null }), "/");
});

test("historical model filters identify the retained provider and model", () => {
  assert.equal(recordOptionLabel({ kind: "PHYSICAL", name: "old-public", provider_name: "Old channel" }), "Old channel / old-public");
  assert.equal(recordOptionLabel({ kind: "LOGICAL", name: "old-logical", provider_name: null }), "old-logical");
});

test("record counts are integers at base units and compact decimals omit trailing zeros", () => {
  for (const [value, expected] of [["0", "0"], ["2", "2"], ["999", "999"], ["1000", "1,000"], ["1200", "1,200"], ["1230", "1,230"], ["1000000", "1,000,000"], ["235690000", "235,690,000"]]) assert.equal(recordTokenText(value, "en"), expected);
  assert.equal(recordTokenText(null, "en"), null);
  for (const [value, expected] of [["0.00", "0"], ["2.000", "2"], ["1.2300", "1.23"], ["0.0100", "0.01"], ["1000", "1000"]]) assert.equal(recordDecimalText(value), expected);
  assert.equal(recordKeyText({ key_name: "Daily Key", key_mask: "cyder-123***abcd" }), "Daily Key cyder-123***abcd");
});

test("record durations use exact seconds with at most three decimals and omit trailing zeros", () => {
  for (const [milliseconds, expected] of [[0, "0"], [1, "0.001"], [10, "0.01"], [100, "0.1"], [1000, "1"], [1200, "1.2"], [1234, "1.234"], [60000, "60"], [9007199254739999, "9007199254739.999"]]) assert.equal(recordSecondsText(milliseconds), expected);
  for (const value of [null, undefined, -1, 1.5, Infinity, Number.MAX_SAFE_INTEGER + 1]) assert.equal(recordSecondsText(value), null);
  const record = { usage: { primary_output_tokens: "4" }, upstream_request_sent_after_ms: 34, first_token_after_ms: 234, total_duration_ms: 1234, actual_response_mode: "STREAMING" };
  assert.equal(recordSpeedText(record), "3");
  assert.equal(recordSpeedText({ ...record, first_token_after_ms: null, actual_response_mode: "NON_STREAMING" }), "≈3.33");
  assert.equal(recordSpeedText({ ...record, actual_response_mode: "NOT_FORMED" }), null);
  assert.equal(recordCacheText({ known_input_tokens: "10", known_cache_read_input_tokens: "0" }), "0%");
  assert.equal(recordCacheText({ known_input_tokens: "2000", known_cache_read_input_tokens: "1000" }), "50%");
  assert.equal(recordCacheText({ known_input_tokens: "0", known_cache_read_input_tokens: "0" }), null);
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

test("hierarchical model groups use Provider IDs and keep duplicate display names separate", () => {
  const first = { kind: "PHYSICAL", id: "9007199254740993", name: "old-public", provider_id: "9223372036854775806", provider_name: "Same name" };
  const second = { ...first, id: "9007199254740994", provider_id: "9223372036854775807" };
  const logical = { kind: "LOGICAL", id: first.id, name: "logical", provider_id: null, provider_name: null };
  const groups = recordModelGroups([first, { ...first, name: "another historical alias" }, second, logical]);
  assert.equal(groups.length, 2);
  assert.deepEqual(groups.map(group => group.key), [first.provider_id, second.provider_id]);
  assert.deepEqual(groups[0].models, [first]);
  const filters = { model_id: "1", logical_model_id: "2", api_key_id: "7", status: "ERROR", received_at_from: 1001 };
  assert.deepEqual(recordModelSelection(filters, logical), { logical_model_id: logical.id, api_key_id: "7", status: "ERROR", received_at_from: 1001 });
  assert.deepEqual(recordModelSelection(filters, first), { model_id: first.id, api_key_id: "7", status: "ERROR", received_at_from: 1001 });
  assert.deepEqual(recordModelSelection(filters, null), { api_key_id: "7", status: "ERROR", received_at_from: 1001 });
  assert.equal(filters.model_id, "1");
});

test("calendar and time changes preserve milliseconds and allow independent open boundaries", () => {
  const value = "2026-10-27T01:02:03.009";
  assert.equal(recordDateTimePart(value, "date"), "2026-10-27");
  assert.equal(recordDateTimePart(value, "second"), "03");
  assert.equal(recordDateTimeChange(value, "date", "2026-10-28"), "2026-10-28T01:02:03.009");
  assert.equal(recordDateTimeChange(value, "hour", "23"), "2026-10-27T23:02:03.009");
  assert.equal(recordDateTimeChange(value, "minute", "59"), "2026-10-27T01:59:03.009");
  assert.equal(recordDateTimeChange(value, "second", "59"), "2026-10-27T01:02:59.009");
  assert.equal(recordDateTimeChange(value, "time", "23:59:58"), "2026-10-27T23:59:58.009");
  assert.equal(recordTimeBounds(recordDateTimeChange(value, "time", "25:61:00"), ""), null);
  assert.equal(recordDateTimeChange("", "date", "2026-10-28"), "2026-10-28T00:00:00");
  assert.equal(recordDateTimeChange("", "hour", "01"), "");
  assert.deepEqual(recordTimeBounds(value, ""), { received_at_from: new Date(value).getTime(), received_at_to: undefined });
  assert.deepEqual(recordTimeBounds("", value), { received_at_from: undefined, received_at_to: new Date(value).getTime() });
  for (const invalid of ["2026-02-30T01:02:03", "2026-10-27T24:00:00", "2026-10-27", "invalid"]) assert.equal(recordTimeBounds(invalid, ""), null);
});

test("personal price rows omit absent images while retaining zero and unknown token observations", () => {
  const owner = { usage: [
    { measure: "IMAGE", direction: "INPUT", purpose: "REFERENCE_IMAGE", quantity: "0" },
    { measure: "IMAGE", direction: "INPUT", purpose: "MASK_IMAGE" },
    { measure: "IMAGE", direction: "INPUT", purpose: "REFERENCE_IMAGE", quantity: "2" },
    { measure: "TOKEN", direction: "INPUT", quantity: "0" },
    { measure: "TOKEN", direction: "OUTPUT" },
  ], images: [{ result_id: "real-output", result_class: "FINAL" }], pricing: null };
  assert.deepEqual(personalBillingRows(owner).map(row => [row.labelKey, row.quantity]), [["referenceImages", "2"], ["input", "0"], ["output", null], ["outputImages", "1"]]);
  assert.equal(personalBillingRows({ usage: [], images: [], pricing: null }).length, 0);
});

test("personal prices use exact saved wallet FX and preserve unavailable and zero", () => {
  const same = { currency: "USD", wallet_currency: "USD", fx: null };
  assert.equal(walletPrice("2000000000000", same), "2");
  assert.equal(walletPrice("0", same), "0");
  const converted = { ...same, wallet_currency: "CNY", fx: { numerator: "7", denominator: "1" } };
  assert.equal(walletPrice("2000000000000", converted), "14");
  assert.equal(walletPrice("9007199254740993", converted), "63050.394783186951");
  assert.equal(walletPrice("1", { ...converted, fx: { numerator: "1", denominator: "2" } }), "0.000000000001");
  for (const pricing of [null, { ...converted, fx: null }, { ...converted, fx: { numerator: "1", denominator: "0" } }, { ...same, currency: null }]) assert.equal(walletPrice("1", pricing), null);
  assert.equal(walletPrice(null, same), null);
  assert.equal(walletPrice("-1", same), null);
  for (const pricing of [null, {}, { adjustment_factor_permille: null }, { adjustment_factor_permille: 1_000 }]) assert.equal(hasPricingAdjustment(pricing), false);
  for (const factor of [0, 500, 1500]) assert.equal(hasPricingAdjustment({ adjustment_factor_permille: factor }), true);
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
