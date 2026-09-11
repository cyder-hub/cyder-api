import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  ACTIVITY_METER_KEYS,
  TOKEN_METER_KEYS,
  USAGE_DETAIL_KEYS,
  isSafeUsageInteger,
  requestListUsageDisplayState,
  usageEvidenceState,
  usageFactNeedsAttention,
} from "../src/pages/record/composables/usagePresentation.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("Usage evidence keeps N/A, unavailable, known zero, and known positive distinct", () => {
  assert.equal(usageEvidenceState(null), "NOT_APPLICABLE");
  assert.equal(
    usageEvidenceState({ quantity: null, source: "UNAVAILABLE" }),
    "UNAVAILABLE",
  );
  assert.equal(
    usageEvidenceState({ quantity: 0, source: "DERIVED_EXACT" }),
    "KNOWN_ZERO",
  );
  assert.equal(
    usageEvidenceState({ quantity: 7, source: "PROVIDER_REPORTED" }),
    "KNOWN",
  );
  assert.equal(isSafeUsageInteger(Number.MAX_SAFE_INTEGER), true);
  assert.equal(isSafeUsageInteger(Number.MAX_SAFE_INTEGER + 1), false);
});

test("list usage distinguishes no Fact, observed zero, lower bound, and unsafe i64", () => {
  const base = {
    fact_present: true,
    billability: "BILLABLE",
    completeness: "COMPLETE",
    finality: "FINAL",
    observed_total_tokens: 0,
    known_token_lower_bound: 0,
    token_usage_gap: false,
  };
  assert.equal(
    requestListUsageDisplayState({
      ...base,
      fact_present: false,
      billability: null,
      completeness: null,
      finality: null,
      observed_total_tokens: null,
      known_token_lower_bound: null,
    }),
    "NO_FACT",
  );
  assert.equal(requestListUsageDisplayState(base), "OBSERVED_TOTAL");
  assert.equal(
    requestListUsageDisplayState({
      ...base,
      completeness: "PARTIAL",
      observed_total_tokens: null,
      known_token_lower_bound: 7,
      token_usage_gap: true,
    }),
    "KNOWN_LOWER_BOUND",
  );
  assert.equal(
    requestListUsageDisplayState({
      ...base,
      observed_total_tokens: Number.MAX_SAFE_INTEGER + 1,
    }),
    "UNSAFE_INTEGER",
  );
});

test("complete/final and partial/final/non-final status combinations remain orthogonal", () => {
  const fact = (completeness, finality, token_usage_gap) => ({
    completeness,
    finality,
    derived: { token_usage_gap },
  });
  assert.equal(usageFactNeedsAttention(fact("COMPLETE", "FINAL", false)), false);
  assert.equal(usageFactNeedsAttention(fact("PARTIAL", "FINAL", true)), true);
  assert.equal(usageFactNeedsAttention(fact("PARTIAL", "NON_FINAL", true)), true);
});

test("Record Usage UI keeps the fixed contract and merges positive usage with pricing", async () => {
  assert.deepEqual(TOKEN_METER_KEYS, [
    "token_uncached_input",
    "token_cache_write",
    "token_cache_read",
    "token_output",
  ]);
  assert.deepEqual(ACTIVITY_METER_KEYS, [
    "request_count",
    "image_input_count",
    "image_output_count",
  ]);
  assert.deepEqual(USAGE_DETAIL_KEYS, [
    "reasoning_output_tokens",
    "image_input_tokens",
    "image_output_tokens",
  ]);

  const [types, panel, overview, drawer, table, filters, query] = await Promise.all([
    readSource("src/services/types/records.ts"),
    readSource("src/pages/record/components/RecordUsagePanel.vue"),
    readSource("src/pages/record/components/RecordOverviewPanel.vue"),
    readSource("src/pages/record/components/RecordDetailDrawer.vue"),
    readSource("src/pages/record/components/RecordTable.vue"),
    readSource("src/pages/record/components/RecordFilters.vue"),
    readSource("src/pages/record/composables/useRecordQuery.ts"),
  ]);
  assert.match(types, /usage_fact: RequestUsageFact \| null/);
  assert.doesNotMatch(types, /usage_summary/);
  assert.match(panel, /USAGE_DETAIL_KEYS/);
  assert.match(panel, /token_usage_gap/);
  assert.match(panel, /isSafeUsageInteger/);
  assert.match(overview, /usageQuantities/);
  assert.match(overview, /billingRows/);
  assert.match(overview, /costLines/);
  assert.match(drawer, /@open-diagnostics="changeTab\('diagnostics'\)"/);
  assert.match(table, /total_input_tokens/);
  assert.match(table, /output_tokens/);
  assert.match(table, /cache_read_input_tokens/);
  assert.match(filters, /known_token_lower_bound_min/);
  assert.doesNotMatch(`${filters}\n${query}`, /total_tokens_min|total_tokens_max/);
});

test("every locale covers UsageFact state, source, detail, and diagnostic labels", async () => {
  const locales = await Promise.all(
    ["en", "zh"].map((locale) =>
      readSource(`src/i18n/locales/${locale}/messages.json`).then(JSON.parse),
    ),
  );
  for (const messages of locales) {
    const usage = messages.recordPage.usage;
    for (const key of [
      "BILLABLE",
      "NOT_BILLABLE",
      "COMPLETE",
      "PARTIAL",
      "FINAL",
      "NON_FINAL",
    ]) {
      assert.ok(usage.status[key]);
    }
    for (const key of ["NOT_APPLICABLE", "UNAVAILABLE", "UNSAFE_INTEGER"]) {
      assert.ok(usage.states[key]);
    }
    for (const key of ["PROVIDER_REPORTED", "DERIVED_EXACT", "UNAVAILABLE"]) {
      assert.ok(usage.sources[key]);
    }
    assert.ok(usage.reasoningIncluded);
    assert.ok(messages.recordPage.diagnostics.kinds.USAGE_OBSERVATION_DEGRADED);
    assert.ok(messages.recordPage.diagnostics.enum.USAGE);
  }
});
