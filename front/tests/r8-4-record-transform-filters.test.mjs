import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  TRANSFORM_ACTIONS,
  TRANSFORM_DIAGNOSTIC_OUTCOMES,
  TRANSFORM_FAILURE_ORIGINS,
  TRANSFORM_ISSUE_OUTCOMES,
  TRANSFORM_REASON_CODES,
  TRANSFORM_SEGMENTS,
} from "../src/services/types/records.ts";
import {
  DEFAULT_RECORD_FILTERS,
  RECORD_ADVANCED_FILTER_KEYS,
  buildRecordListParams,
  mergeRecordFiltersIntoQuery,
  parseRecordRouteState,
} from "../src/pages/record/composables/useRecordQuery.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");
const TRANSFORM_FILTER_KEYS = [
  "transform_outcome",
  "transform_segment",
  "transform_issue_outcome",
  "transform_action",
  "transform_reason_code",
  "transform_failure_origin",
];

test("all six Transform controls are advanced filters with independent ALL defaults", () => {
  for (const key of TRANSFORM_FILTER_KEYS) {
    assert.equal(DEFAULT_RECORD_FILTERS[key], "ALL");
    assert.ok(RECORD_ADVANCED_FILTER_KEYS.includes(key));
  }

  const parsed = parseRecordRouteState({
    transform_outcome: "EVIDENCE_INCOMPLETE",
    transform_segment: "NON_STREAM_RESPONSE",
    transform_issue_outcome: "OBSERVATION_DEGRADED",
    transform_action: "PASS_THROUGH",
    transform_reason_code: "OBSERVATION_PARSE_FAILED",
    transform_failure_origin: "UPSTREAM_PAYLOAD",
  });
  const params = buildRecordListParams(parsed.filters);
  for (const key of TRANSFORM_FILTER_KEYS) {
    assert.notEqual(parsed.filters[key], "ALL");
    assert.equal(params[key], parsed.filters[key]);
  }
});

test("filter application and chip removal reset paging without disturbing the drawer", () => {
  const current = {
    cursor: "opaque-v2",
    limit: "100",
    request_id: "open-drawer",
    record_tab: "transform",
    transform_outcome: "FATAL_ERROR",
    transform_reason_code: "SOURCE_DECODE_FAILED",
  };
  const parsed = parseRecordRouteState(current);
  const removed = {
    ...parsed.filters,
    transform_reason_code: "ALL",
  };
  const query = mergeRecordFiltersIntoQuery(current, removed);
  assert.equal(query.cursor, undefined);
  assert.equal(query.limit, undefined);
  assert.equal(query.transform_outcome, "FATAL_ERROR");
  assert.equal(query.transform_reason_code, undefined);
  assert.equal(query.request_id, "open-drawer");
  assert.equal(query.record_tab, "transform");
});

test("RecordFilters renders separate localized outcome sets, chips, and mobile-safe controls", async () => {
  const source = await readSource("src/pages/record/components/RecordFilters.vue");
  for (const key of TRANSFORM_FILTER_KEYS) {
    assert.match(source, new RegExp(`update\\('${key}'`));
    assert.match(source, new RegExp(`filters\\.${key}`));
  }
  assert.match(source, /transformOutcomeOptions/);
  assert.match(source, /transformIssueOutcomeOptions/);
  assert.match(source, /TRANSFORM_DIAGNOSTIC_OUTCOMES/);
  assert.match(source, /TRANSFORM_ISSUE_OUTCOMES/);
  assert.match(source, /transformFilterChips/);
  assert.match(source, /appliedTransformFilters/);
  assert.match(source, /allFailureOrigins/);
  assert.match(source, /recordPage\.diagnostics\.enum\./);
  assert.match(source, /grid-cols-1/);
  assert.match(source, /md:grid-cols-2/);
  assert.match(source, /truncate/);
  assert.match(source, /formatRecordDatetimeLocalValue/);
  assert.match(source, /datetime-local" \? "0\.001"/);
  assert.match(source, /noUpstreamProtocol/);
  assert.match(source, /noFailureOrigin/);
  assert.doesNotMatch(source, /Combobox|CommandInput|fuse\.js/i);
});

test("English and Chinese cover every dynamic Transform enum label and glossary term", async () => {
  const [en, zh, enGlossary, zhGlossary] = await Promise.all(
    [
      "src/i18n/locales/en/messages.json",
      "src/i18n/locales/zh/messages.json",
      "src/i18n/locales/en/glossary.json",
      "src/i18n/locales/zh/glossary.json",
    ].map(async (path) => JSON.parse(await readSource(path))),
  );
  for (const messages of [en, zh]) {
    for (const key of [
      "appliedTransformFilters",
      "transformOutcomeLabel",
      "transformSegmentLabel",
      "transformIssueOutcomeLabel",
      "transformActionLabel",
      "transformReasonCodeLabel",
      "transformFailureOriginLabel",
      "allFailureOrigins",
    ]) {
      assert.equal(typeof messages.recordPage.filter[key], "string");
      assert.ok(messages.recordPage.filter[key].length > 0);
    }
    for (const value of [
      ...TRANSFORM_DIAGNOSTIC_OUTCOMES,
      ...TRANSFORM_SEGMENTS,
      ...TRANSFORM_ISSUE_OUTCOMES,
      ...TRANSFORM_ACTIONS,
      ...TRANSFORM_REASON_CODES,
      ...TRANSFORM_FAILURE_ORIGINS,
    ]) {
      assert.equal(typeof messages.recordPage.diagnostics.enum[value], "string");
      assert.ok(messages.recordPage.diagnostics.enum[value].length > 0);
    }
  }
  assert.equal(enGlossary.transform_diagnostics, "Transform Diagnostics");
  assert.equal(zhGlossary.transform_diagnostics, "转换诊断");
});
