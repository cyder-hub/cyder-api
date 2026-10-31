import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  DEFAULT_RECORD_FILTERS,
  buildRecordListParams,
  parseRecordRouteState,
} from "../src/pages/record/composables/useRecordQuery.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("Record query restores current evidence filters and stable numbered pagination", () => {
  const parsed = parseRecordRouteState({
    filter_request_id: " 018f0f55-0000-7000-8000-000000000000 ",
    cursor: "opaque",
    limit: "100",
    provider_id: "7",
  });
  assert.equal(parsed.filters.request_id, "018f0f55-0000-7000-8000-000000000000");
  assert.equal(parsed.filters.provider_id, "7");
  const filtered = buildRecordListParams(parsed.filters, parsed.cursor, parsed.limit);
  assert.equal(filtered.request_id, parsed.filters.request_id);
  assert.equal(filtered.provider_id, 7);
  assert.equal(filtered.page, 1);
  assert.equal(filtered.page_size, 100);
  assert.equal(filtered.cursor, undefined);

  const secondPage = buildRecordListParams(DEFAULT_RECORD_FILTERS, "", 50, 2, 1234);
  assert.equal(secondPage.page, 2);
  assert.equal(secondPage.page_size, 50);
  assert.equal(secondPage.snapshot_at, 1234);
});
test("Record query round-trips the closed request source filter", () => {
  const parsed = parseRecordRouteState({ request_source: "ADMIN_DIAGNOSTIC" });
  assert.equal(parsed.filters.request_source, "ADMIN_DIAGNOSTIC");
  assert.equal(buildRecordListParams(parsed.filters).request_source, "ADMIN_DIAGNOSTIC");
  assert.equal(parseRecordRouteState({ request_source: "forged" }).filters.request_source, "ALL");
});
test("runtime and request projections have no Source authority or retired identity DTO", async () => {
  const sources = await Promise.all([
    readSource("src/services/types/providerRuntime.ts"),
    readSource("src/services/types/records.ts"),
    readSource("src/components/ProviderRuntimeOverview.vue"),
    readSource("src/pages/record/RecordPage.vue"),
  ]);
  for (const source of sources) {
    assert.doesNotMatch(source, /source_id|source_profile_type|upstream_sources|ModelKind|model_kind/);
  }
  assert.match(sources[0], /provider_id: number/);
  assert.match(sources[1], /billing: RequestBilling/);
  assert.match(sources[1], /tools: RequestToolDetail\[\]/);
  assert.match(sources[1], /primary_amount_picos: string/);
  assert.match(sources[1], /totals:/);
  assert.doesNotMatch(sources[1], /usage_quantities|cost_components|cost_lines/);
  assert.match(sources[2], /item\.provider_id/);
});
