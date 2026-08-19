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

test("Overview Drawer uses offset timing fields and stage-aware missing values", async () => {
  const source = await readFile(
    new URL("src/pages/record/components/RecordOverviewDrawer.vue", ROOT),
    "utf8",
  );
  for (const field of [
    "upstream_request_sent_after_ms",
    "upstream_response_headers_after_ms",
    "upstream_first_body_chunk_after_ms",
    "first_response_body_after_ms",
    "first_token_after_ms",
    "max_upstream_response_idle_ms",
  ]) {
    assert.match(source, new RegExp(field));
  }
  assert.match(source, /missingReason/);
  assert.match(source, /notFormedAtStage/);
  assert.doesNotMatch(source, /timeline|firstByte/i);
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
