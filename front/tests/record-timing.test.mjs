import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  emptyValue,
  formatDuration,
  formatMilliseconds,
  invalidValue,
} from "../src/pages/record/composables/recordFormat.ts";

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
