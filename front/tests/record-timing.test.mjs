import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  emptyValue,
  formatDuration,
  formatMilliseconds,
  invalidValue,
} from "../src/pages/record/composables/recordFormat.ts";
import {
  buildRecordTokenSummary,
  calculateRecordTps,
} from "../src/pages/record/composables/recordUsagePresentation.ts";
import { formatPicoAmountString } from "../src/pages/record/composables/costPresentation.ts";

const ROOT = new URL("../", import.meta.url);

test("record timing preserves zero durations and rejects reversed stages", () => {
  assert.equal(formatDuration(0, 0), "0.000 s");
  assert.equal(formatDuration(1_000, 500), invalidValue);
  assert.equal(formatDuration(null, 500), emptyValue);
  assert.equal(formatMilliseconds(0), "0 ms");
  assert.equal(formatMilliseconds(null), emptyValue);
});

test("Overview panel prioritizes TTFT, TPS, and total duration without empty timing rows", async () => {
  const [overview, table] = await Promise.all([
    readFile(new URL("src/pages/record/components/RecordOverviewPanel.vue", ROOT), "utf8"),
    readFile(new URL("src/pages/record/components/RecordTable.vue", ROOT), "utf8"),
  ]);
  for (const source of [overview, table]) {
    assert.match(source, /first_token_after_ms/);
    assert.match(source, /total_duration_ms/);
    assert.match(source, /const tps/);
  }
  assert.match(table, /output \/ \(generationMs \/ 1000\)/);
  assert.doesNotMatch(overview, /upstream_response_headers_after_ms|max_upstream_response_idle_ms/);
  assert.doesNotMatch(overview, /missingReason|notFormedAtStage/);
  assert.doesNotMatch(overview, /timeline|firstByte/i);
});

test("timing and null-state labels stay aligned in both locales", async () => {
  const locales = await Promise.all(
    ["en", "zh"].map((locale) =>
      readFile(new URL(`src/i18n/locales/${locale}/messages.json`, ROOT), "utf8").then(
        JSON.parse,
      ),
    ),
  );
  for (const messages of locales) {
    assert.ok(messages.recordPage.detail.fields.firstResponseBody);
    assert.ok(messages.recordPage.detail.fields.firstToken);
    assert.ok(messages.recordPage.detail.fields.maxIdle);
    assert.ok(messages.recordPage.value.notFormedAtStage);
    assert.ok(messages.recordPage.value.notObserved);
  }
});

test("request overview keeps zero and positive token evidence distinct and derives TTFT throughput", async () => {
  const summary = buildRecordTokenSummary({
    usage_fact: {
      meters: {
        token_uncached_input: { quantity: 14_834, source: "PROVIDER_REPORTED" },
        token_cache_write: { quantity: 0, source: "DERIVED_EXACT" },
        token_cache_read: { quantity: 1_000, source: "PROVIDER_REPORTED" },
        token_output: { quantity: 1_102, source: "PROVIDER_REPORTED" },
        request_count: { quantity: 1, source: "DERIVED_EXACT" },
        image_input_count: null,
        image_output_count: null,
      },
      details: {
        reasoning_output_tokens: { quantity: 12, source: "PROVIDER_REPORTED" },
        image_input_tokens: { quantity: 0, source: "DERIVED_EXACT" },
        image_output_tokens: null,
      },
      derived: {
        total_input_tokens: 15_834,
        total_tokens: 16_936,
        known_token_lower_bound: 16_936,
        token_usage_gap: false,
      },
    },
  });

  assert.equal(summary.input, 15_834);
  assert.equal(summary.output, 1_102);
  assert.equal(summary.cacheWrite, 0);
  assert.equal(summary.cacheRead, 1_000);
  assert.equal(summary.reasoning, 12);
  assert.equal(summary.imageInput, 0);
  assert.equal(summary.cacheRate, 1_000 / 15_834);
  assert.equal(calculateRecordTps(summary.output, 200, 1_500), 1_102 / 1.3);
  assert.equal(calculateRecordTps(summary.output, null, 1_500), null);
  assert.equal(calculateRecordTps(summary.output, 1_500, 1_500), null);
});

test("request amount views keep exact USD picos and separate source/account states", async () => {
  assert.equal(formatPicoAmountString("1234567890123", "USD"), "USD 1.234567890123");
  assert.equal(formatPicoAmountString("0", "USD"), "USD 0.00");
  assert.equal(formatPicoAmountString("-250000000000", "USD"), "USD -0.25");
  assert.equal(formatPicoAmountString("not-a-number", "USD"), null);

  const [overview, money, costPanel] = await Promise.all([
    readFile(new URL("src/pages/record/components/RecordOverviewPanel.vue", ROOT), "utf8"),
    readFile(new URL("src/pages/record/components/RecordMoneySummary.vue", ROOT), "utf8"),
    readFile(new URL("src/pages/record/components/RecordCostPanel.vue", ROOT), "utf8"),
  ]);
  assert.match(overview, /HelpHint/);
  assert.match(overview, /tokenDetails/);
  assert.match(overview, /cache_write/);
  assert.match(overview, /RecordMoneySummary/);
  assert.match(money, /formatPicoAmountString/);
  assert.match(money, /data-money-view/);
  assert.match(money, /settlementMissing/);
  assert.match(costPanel, /RecordMoneySummary/);
});
