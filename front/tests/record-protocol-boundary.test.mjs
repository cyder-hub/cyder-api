import test from "node:test";
import assert from "node:assert/strict";

import {
  buildRecordListParams,
  mergeRecordFiltersIntoQuery,
  parseRecordRouteState,
} from "../src/pages/record/composables/useRecordQuery.ts";

test("record query uses only the four public downstream protocols", () => {
  for (const downstream_protocol of ["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"]) {
    const parsed = parseRecordRouteState({ downstream_protocol });
    assert.equal(parsed.filters.downstream_protocol, downstream_protocol);
    assert.equal(
      buildRecordListParams(parsed.filters).downstream_protocol,
      downstream_protocol,
    );
  }
});

test("record query rejects provider dialects and does not emit legacy protocol fields", () => {
  for (const downstream_protocol of ["OLLAMA", "GEMINI_OPENAI", "UNKNOWN"]) {
    const parsed = parseRecordRouteState({ downstream_protocol });
    assert.equal(parsed.filters.downstream_protocol, "ALL");
    assert.equal(buildRecordListParams(parsed.filters).downstream_protocol, undefined);
  }
  const query = mergeRecordFiltersIntoQuery(
    { user_api_type: "OPENAI" },
    parseRecordRouteState({ downstream_protocol: "RESPONSES" }).filters,
  );
  assert.equal(query.downstream_protocol, "RESPONSES");
  assert.equal(query.user_api_type, "OPENAI");
});
