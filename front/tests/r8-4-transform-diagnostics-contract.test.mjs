import test from "node:test";
import assert from "node:assert/strict";

import {
  TRANSFORM_ACTIONS,
  TRANSFORM_DIAGNOSTIC_OUTCOMES,
  TRANSFORM_FAILURE_ORIGINS,
  TRANSFORM_ISSUE_OUTCOMES,
  TRANSFORM_REASON_CODES,
  TRANSFORM_SEGMENTS,
} from "../src/services/types/records.ts";
import { buildRecordListQuery } from "../src/services/query.ts";
import {
  DEFAULT_RECORD_FILTERS,
  buildProviderTransformRecordLocation,
  buildRecordListParams,
  buildTransformIssueRecordLocation,
  buildTransformOutcomeRecordLocation,
  formatRecordDatetimeLocalValue,
  mergeRecordFiltersIntoQuery,
  parseRecordRouteState,
} from "../src/pages/record/composables/useRecordQuery.ts";

const WINDOW = { window_start: 1_788_288_000_000, window_end: 1_788_291_600_000 };

test("Transform diagnostics closed enums match the backend read contract", () => {
  assert.deepEqual(TRANSFORM_DIAGNOSTIC_OUTCOMES, [
    "FATAL_ERROR",
    "EXPLICIT_REJECT",
    "CONTROLLED_LOSS_MAJOR",
    "EVIDENCE_INCOMPLETE",
    "OBSERVATION_DEGRADED",
    "CONTROLLED_LOSS_MINOR",
    "LOSSLESS",
    "PASSTHROUGH",
    "NOT_REQUIRED",
  ]);
  assert.deepEqual(TRANSFORM_SEGMENTS, [
    "REQUEST",
    "NON_STREAM_RESPONSE",
    "STREAM_RESPONSE",
  ]);
  assert.deepEqual(TRANSFORM_ISSUE_OUTCOMES, [
    "FATAL_ERROR",
    "EXPLICIT_REJECT",
    "CONTROLLED_LOSS_MAJOR",
    "OBSERVATION_DEGRADED",
    "CONTROLLED_LOSS_MINOR",
  ]);
  assert.equal(TRANSFORM_ACTIONS.length, 6);
  assert.equal(TRANSFORM_FAILURE_ORIGINS.length, 5);
  assert.equal(TRANSFORM_REASON_CODES.length, 52);
  assert.equal(new Set(TRANSFORM_REASON_CODES).size, TRANSFORM_REASON_CODES.length);
  assert.ok(TRANSFORM_REASON_CODES.includes("SOURCE_DECODE_FAILED"));
  assert.ok(TRANSFORM_REASON_CODES.includes("STREAM_EVENT_TYPE_MISMATCH"));
});

test("all six filters round-trip, use the first duplicate, and serialize to service params", () => {
  const parsed = parseRecordRouteState({
    transform_outcome: ["EVIDENCE_INCOMPLETE", "FATAL_ERROR"],
    transform_segment: ["STREAM_RESPONSE", "REQUEST"],
    transform_issue_outcome: ["CONTROLLED_LOSS_MAJOR", "FATAL_ERROR"],
    transform_action: ["DROP", "TERMINATE"],
    transform_reason_code: ["UNSUPPORTED_CONTENT", "SOURCE_DECODE_FAILED"],
    transform_failure_origin: ["TARGET_CAPABILITY", "UPSTREAM_PAYLOAD"],
  });
  assert.deepEqual(
    {
      transform_outcome: parsed.filters.transform_outcome,
      transform_segment: parsed.filters.transform_segment,
      transform_issue_outcome: parsed.filters.transform_issue_outcome,
      transform_action: parsed.filters.transform_action,
      transform_reason_code: parsed.filters.transform_reason_code,
      transform_failure_origin: parsed.filters.transform_failure_origin,
    },
    {
      transform_outcome: "EVIDENCE_INCOMPLETE",
      transform_segment: "STREAM_RESPONSE",
      transform_issue_outcome: "CONTROLLED_LOSS_MAJOR",
      transform_action: "DROP",
      transform_reason_code: "UNSUPPORTED_CONTENT",
      transform_failure_origin: "TARGET_CAPABILITY",
    },
  );
  const params = buildRecordListParams(parsed.filters);
  assert.equal(params.transform_outcome, "EVIDENCE_INCOMPLETE");
  assert.equal(params.transform_segment, "STREAM_RESPONSE");
  assert.equal(params.transform_issue_outcome, "CONTROLLED_LOSS_MAJOR");
  assert.equal(params.transform_action, "DROP");
  assert.equal(params.transform_reason_code, "UNSUPPORTED_CONTENT");
  assert.equal(params.transform_failure_origin, "TARGET_CAPABILITY");

  const query = new URLSearchParams(buildRecordListQuery(params));
  for (const key of [
    "transform_outcome",
    "transform_segment",
    "transform_issue_outcome",
    "transform_action",
    "transform_reason_code",
    "transform_failure_origin",
  ]) {
    assert.equal(query.get(key), String(params[key]));
  }
});

test("invalid Transform values canonicalize to ALL and filter application clears cursor", () => {
  const parsed = parseRecordRouteState({
    transform_outcome: "fatal_error",
    transform_segment: "RESPONSE",
    transform_issue_outcome: "LOSSLESS",
    transform_action: "delete",
    transform_reason_code: "FREE_FORM",
    transform_failure_origin: "PROVIDER",
  });
  for (const key of [
    "transform_outcome",
    "transform_segment",
    "transform_issue_outcome",
    "transform_action",
    "transform_reason_code",
    "transform_failure_origin",
  ]) {
    assert.equal(parsed.filters[key], "ALL");
  }

  const next = mergeRecordFiltersIntoQuery(
    {
      cursor: "stale-v2-cursor",
      request_id: "drawer-request",
      record_tab: "transform",
      unknown_key: "preserved-by-existing-policy",
    },
    { ...DEFAULT_RECORD_FILTERS, transform_outcome: "FATAL_ERROR" },
  );
  assert.equal(next.cursor, undefined);
  assert.equal(next.transform_outcome, "FATAL_ERROR");
  assert.equal(next.request_id, "drawer-request");
  assert.equal(next.record_tab, "transform");
  assert.equal(next.unknown_key, "preserved-by-existing-policy");
});

test("Dashboard outcome navigation uses only outcome and absolute half-open bounds", () => {
  assert.deepEqual(
    buildTransformOutcomeRecordLocation("FATAL_ERROR", WINDOW),
    {
      path: "/record",
      query: {
        received_at_from: "1788288000000",
        received_at_to: "1788291600000",
        transform_outcome: "FATAL_ERROR",
      },
    },
  );
});

test("Top issue navigation carries the full tuple but never request outcome", () => {
  const location = buildTransformIssueRecordLocation(
    {
      downstream_protocol: "RESPONSES",
      upstream_protocol: "ANTHROPIC",
      outcome: "CONTROLLED_LOSS_MAJOR",
      action: "DROP",
      reason_code: "UNSUPPORTED_CONTENT",
      failure_origin: "TARGET_CAPABILITY",
      affected_request_count: 4,
      occurrence_count: 9,
    },
    WINDOW,
  );
  assert.deepEqual(location.query, {
    received_at_from: "1788288000000",
    received_at_to: "1788291600000",
    downstream_protocol: "RESPONSES",
    upstream_protocol: "ANTHROPIC",
    transform_issue_outcome: "CONTROLLED_LOSS_MAJOR",
    transform_action: "DROP",
    transform_reason_code: "UNSUPPORTED_CONTENT",
    transform_failure_origin: "TARGET_CAPABILITY",
  });
  assert.equal("transform_outcome" in location.query, false);

  const nullable = buildTransformIssueRecordLocation(
    {
      downstream_protocol: "GEMINI",
      upstream_protocol: null,
      outcome: "OBSERVATION_DEGRADED",
      action: "PASS_THROUGH",
      reason_code: "OBSERVATION_PARSE_FAILED",
      failure_origin: null,
      affected_request_count: 1,
      occurrence_count: 1,
    },
    WINDOW,
  );
  assert.equal(nullable.query.upstream_protocol_is_null, "true");
  assert.equal(nullable.query.transform_failure_origin_is_null, "true");

  const parsed = parseRecordRouteState(nullable.query);
  assert.equal(parsed.filters.upstream_protocol, "NULL");
  assert.equal(parsed.filters.transform_failure_origin, "NULL");
  const params = buildRecordListParams(parsed.filters);
  assert.equal(params.upstream_protocol, undefined);
  assert.equal(params.upstream_protocol_is_null, true);
  assert.equal(params.transform_failure_origin, undefined);
  assert.equal(params.transform_failure_origin_is_null, true);
  const query = new URLSearchParams(buildRecordListQuery(params));
  assert.equal(query.get("upstream_protocol_is_null"), "true");
  assert.equal(query.get("transform_failure_origin_is_null"), "true");

  const nonNullParsed = parseRecordRouteState({
    upstream_protocol_is_null: "false",
    transform_failure_origin_is_null: "false",
  });
  assert.equal(nonNullParsed.filters.upstream_protocol, "NOT_NULL");
  assert.equal(nonNullParsed.filters.transform_failure_origin, "NOT_NULL");
  const nonNullParams = buildRecordListParams(nonNullParsed.filters);
  assert.equal(nonNullParams.upstream_protocol_is_null, false);
  assert.equal(nonNullParams.transform_failure_origin_is_null, false);
});

test("diagnostic epoch bounds stay exact while datetime-local controls show local values", () => {
  const location = buildTransformOutcomeRecordLocation("FATAL_ERROR", WINDOW);
  const parsed = parseRecordRouteState(location.query);
  assert.equal(parsed.filters.received_at_from, String(WINDOW.window_start));
  assert.equal(parsed.filters.received_at_to, String(WINDOW.window_end));

  const displayedFrom = formatRecordDatetimeLocalValue(
    parsed.filters.received_at_from,
  );
  const displayedTo = formatRecordDatetimeLocalValue(parsed.filters.received_at_to);
  assert.match(displayedFrom, /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}$/);
  assert.match(displayedTo, /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}$/);
  assert.equal(Date.parse(displayedFrom), WINDOW.window_start);
  assert.equal(Date.parse(displayedTo), WINDOW.window_end);

  const params = buildRecordListParams(parsed.filters);
  assert.equal(params.received_at_from, WINDOW.window_start);
  assert.equal(params.received_at_to, WINDOW.window_end);
  const merged = mergeRecordFiltersIntoQuery(
    {},
    {
      ...DEFAULT_RECORD_FILTERS,
      received_at_from: displayedFrom,
      received_at_to: displayedTo,
    },
  );
  assert.equal(merged.received_at_from, String(WINDOW.window_start));
  assert.equal(merged.received_at_to, String(WINDOW.window_end));
});

test("Provider signal navigation includes provider/source/outcome and absolute bounds", () => {
  const location = buildProviderTransformRecordLocation(
    7,
    {
      source_id: 71,
      scope_request_count: 8,
      classified_request_count: 8,
      not_reached_request_count: 0,
      attention_request_count: 3,
      evidence_incomplete_request_count: 1,
      highest_attention_outcome: "EXPLICIT_REJECT",
      highest_attention_request_count: 2,
    },
    WINDOW,
  );
  assert.deepEqual(location.query, {
    received_at_from: "1788288000000",
    received_at_to: "1788291600000",
    provider_id: "7",
    source_id: "71",
    transform_outcome: "EXPLICIT_REJECT",
  });
  assert.throws(
    () =>
      buildTransformOutcomeRecordLocation("FATAL_ERROR", {
        window_start: WINDOW.window_end,
        window_end: WINDOW.window_start,
      }),
    RangeError,
  );
});
