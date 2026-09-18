import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  DEFAULT_RECORD_FILTERS,
  buildRecordListParams,
  buildProviderTransformRecordLocation,
  parseRecordRouteState,
} from "../src/pages/record/composables/useRecordQuery.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("Record Channel API filters round-trip to the frozen query contract", () => {
  const parsed = parseRecordRouteState({ channel_type: "GEMINI", api_id: "openai_chat" });
  assert.equal(parsed.filters.channel_type, "GEMINI");
  assert.equal(parsed.filters.api_id, "openai_chat");
  const params = buildRecordListParams(parsed.filters);
  assert.equal(params.channel_type, "GEMINI");
  assert.equal(params.api_id, "openai_chat");
  assert.equal(buildRecordListParams(DEFAULT_RECORD_FILTERS).channel_type, undefined);
});

test("Provider Runtime drill-down uses Provider and Channel API identity", () => {
  const location = buildProviderTransformRecordLocation(
    7,
    {
      provider_id: 7,
      channel_api: { channel_type: "OPENAI", api_id: "responses" },
      scope_request_count: 3,
      classified_request_count: 3,
      not_reached_request_count: 0,
      attention_request_count: 1,
      highest_attention_outcome: "LOSSY",
      highest_attention_request_count: 1,
    },
    { window_start: 100, window_end: 200 },
  );
  assert.equal(location.query.provider_id, "7");
  assert.equal(location.query.channel_type, "OPENAI");
  assert.equal(location.query.api_id, "responses");
  assert.equal("source_id" in location.query, false);
});

test("runtime and record surfaces expose Channel API without Source authority", async () => {
  const sources = await Promise.all([
    readSource("src/services/types/providerRuntime.ts"),
    readSource("src/services/types/records.ts"),
    readSource("src/pages/provider-runtime/ProviderRuntimePage.vue"),
    readSource("src/pages/record/RecordPage.vue"),
  ]);
  for (const source of sources) {
    assert.doesNotMatch(source, /source_id|source_profile_type|upstream_sources/);
  }
  assert.match(sources[0], /channel_api: \{ channel_type: ChannelType; api_id: ChannelApiId \}/);
  assert.match(sources[1], /selection_reason: ChannelApiSelectionReason/);
  assert.match(sources[2], /channel_type: item\.channel_api\.channel_type/);
});
