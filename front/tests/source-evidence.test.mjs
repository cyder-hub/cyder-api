import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  formatSafeSourceBaseUrl,
  formatSourceIdentity,
} from "../src/utils/sourceEvidence.ts";
import {
  DEFAULT_RECORD_FILTERS,
  buildRecordListParams,
  parseRecordRouteState,
} from "../src/pages/record/composables/useRecordQuery.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("Source evidence distinguishes a selected Source from a pre-routing failure", () => {
  assert.equal(
    formatSourceIdentity(
      {
        source_id: 42,
        source_profile_type: "OPENAI",
      },
      "Source not selected",
    ),
    "#42 · OPENAI",
  );
  assert.equal(
    formatSourceIdentity(
      {
        source_id: null,
        source_profile_type: null,
      },
      "Source not selected",
    ),
    "Source not selected",
  );
});

test("Source base URL display strips credentials, query, and fragment", () => {
  assert.equal(
    formatSafeSourceBaseUrl(
      "https://user:secret@example.com/v1?api-key=secret#fragment",
      "/",
    ),
    "https://example.com/v1",
  );
  assert.equal(formatSafeSourceBaseUrl("not a url", "/"), "/");
});

test("Record Source filter round-trips to the source_id API query", () => {
  const parsed = parseRecordRouteState({ source_id: "42" });
  assert.equal(parsed.filters.source_id, "42");
  assert.equal(buildRecordListParams(parsed.filters).source_id, 42);
  assert.equal(buildRecordListParams(DEFAULT_RECORD_FILTERS).source_id, undefined);
});

test("Record and Runtime views render Source-first evidence without legacy Runtime fields", async () => {
  const [recordTypes, runtimeTypes, recordTable, recordDetail, runtimePage, runtimeCards, runtimeTable] =
    await Promise.all([
      readSource("src/services/types/records.ts"),
      readSource("src/services/types/providerRuntime.ts"),
      readSource("src/pages/record/components/RecordTable.vue"),
      readSource("src/pages/record/components/RecordOverviewPanel.vue"),
      readSource("src/pages/provider-runtime/ProviderRuntimePage.vue"),
      readSource("src/pages/provider-runtime/components/ProviderRuntimeCards.vue"),
      readSource("src/pages/provider-runtime/components/ProviderRuntimeTable.vue"),
    ]);

  assert.match(recordTypes, /interface HistoricalSourceSummary/);
  assert.match(recordTypes, /profile_type:/);
  for (const field of ["source_id", "source_profile_type"]) {
    assert.match(runtimeTypes, new RegExp(`${field}:`));
  }
  assert.doesNotMatch(recordTypes, /source_key:/);
  assert.doesNotMatch(runtimeTypes, /source_key:/);
  assert.match(recordTypes, /selection_reason:\s*string/);
  assert.match(recordTypes, /provider_credential:\s*HistoricalCredential\s*\|\s*null/);
  assert.doesNotMatch(recordTypes, /base_url:\s*UrlMetadata/);
  assert.match(runtimeTypes, /source_base_url:/);
  assert.doesNotMatch(runtimeTypes, /provider_type:/);
  assert.doesNotMatch(runtimeTypes, /\n\s*use_proxy:/);

  assert.match(recordTable, /record\.target\.provider\.name/);
  assert.match(recordTable, /record\.target\.model\.public_name/);
  assert.doesNotMatch(recordTable, /target\?\.source\.id/);
  assert.doesNotMatch(recordDetail, /source\.id|provider_credential|selection_reason/);
  assert.match(recordDetail, /record\.upstream\.protocol/);
  assert.match(runtimePage, /source_id: String\(item\.source_id\)/);
  assert.match(runtimeCards, /providerRuntimePage\.source\.title/);
  assert.match(runtimeTable, /providerRuntimePage\.table\.runtime/);
  assert.doesNotMatch(runtimeCards, /circuitScope/);
  assert.doesNotMatch(runtimeTable, /sourceCircuit/);
  assert.doesNotMatch(runtimeCards, /\{\{\s*item\.source_base_url\s*\}\}/);
  assert.doesNotMatch(runtimeTable, /\{\{\s*item\.source_base_url\s*\}\}/);
});
