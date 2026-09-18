import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  diagnosticFields,
  diagnosticKindIsProblem,
  diagnosticTimelineEntries,
  diagnosticTimelineEvents,
  patchDiagnosticEvents,
  patchEventsByKind,
  transformDiagnosticEvents,
  transformEventsForSegment,
  transformOmittedIssueFactCount,
  transformSegmentViews,
} from "../src/pages/record/composables/diagnosticPresentation.ts";

const ROOT = new URL("../", import.meta.url);

test("current policy fields come from frozen selected/failed proof; old events stay readable", () => {
  const old = { kind: "CHANNEL_API_SELECTED", detail: { identity: { provider_id: 7, model_id: 12, api: { channel_type: "OPENAI", api_id: "chat_completions" }, request_contract: "CHAT_COMPLETIONS" }, downstream_protocol: "OPENAI", reason: "PROTOCOL_MATCH", total_count: 2, eligible_count: 1, protocol_match_count: 1 } };
  assert.ok(!diagnosticFields(old).some((field) => field.label === "defaultApi"));
  const frozen = { policy: { default_api: "responses", disabled_apis: ["chat_completions"] } };
  const current = { ...old, detail: { ...old.detail, reason: "INSTANCE_DEFAULT", generation_selection: { policy: frozen } } };
  const fields = diagnosticFields(current);
  assert.equal(fields.find((field) => field.label === "defaultApi").value, "responses");
  assert.deepEqual(fields.find((field) => field.label === "disabledApis").value, ["chat_completions"]);
  assert.equal(fields.find((field) => field.label === "reason").value, "INSTANCE_DEFAULT");
  const failed = { kind: "CHANNEL_API_PLANNING_FAILED", detail: { provider_id: 7, channel_type: "OPENAI", operation: "GENERATION", downstream_protocol: "OPENAI", failure: "NO_LEGAL_API", total_count: 2, eligible_count: 0, protocol_match_count: 0, generation_planning_failure: { policy: frozen } } };
  assert.deepEqual(diagnosticFields(failed).find((field) => field.label === "disabledApis").value, ["chat_completions"]);
});
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

const common = (
  sequence,
  kind,
  scope,
  detail,
  occurredAfterMs = sequence,
  stage = "patch",
) => ({
  sequence,
  scope,
  stage,
  kind,
  event_schema_version: 4,
  occurred_after_ms: occurredAfterMs,
  summary: `summary-${kind}`,
  summary_truncated: false,
  summary_original_bytes: 10,
  detail,
});

const events = [
  common(1, "CHANNEL_API_SELECTED", "CHANNEL_API", {
    identity: {
      provider_id: 7, provider_version_id: 70, model_id: 12, model_version_id: 120,
      api: { channel_type: "OPENAI", api_id: "responses" },
      request_contract: "RESPONSES", rules_version: 1,
    },
    downstream_protocol: "OPENAI",
    reason: "PROTOCOL_MATCH",
    total_count: 3,
    eligible_count: 2,
    protocol_match_count: 1,
  }, 5),
  common(2, "CHANNEL_API_PLANNING_FAILED", "CHANNEL_API", {
    provider_id: 7,
    channel_type: "GEMINI",
    operation: "GENERATION",
    downstream_protocol: "GEMINI",
    failure: "NO_LEGAL_API",
    total_count: 3,
    eligible_count: 2,
    protocol_match_count: 0,
  }, 5),
  common(3, "ACL_ALLOWED", "API_KEY_ACL", {
    origin: "RULE",
    effect: "ALLOW",
    rule_id: 4,
    rule_scope: "MODEL",
  }),
  common(4, "ACL_DENIED", "API_KEY_ACL", {
    origin: "DEFAULT",
    effect: "DENY",
    rule_id: null,
    rule_scope: null,
  }),
  common(5, "GOVERNANCE_ADMITTED", "API_KEY_GOVERNANCE", {}),
  common(6, "GOVERNANCE_REJECTED", "API_KEY_GOVERNANCE", {
    dimension: "DAILY_TOKENS",
    limit: 200,
    observed: 201,
    retry_after_ms: 500,
  }),
  common(7, "GOVERNANCE_FAILED", "API_KEY_GOVERNANCE", {
    failure: "RUNTIME_STATE_UNAVAILABLE",
  }),
  common(8, "PROVIDER_KEY_SELECTED", "PROVIDER_KEY", {
    strategy: "QUEUE",
    eligible_count: 2,
    provider_key_id: 9,
  }),
  common(9, "PROVIDER_KEY_SELECTION_FAILED", "PROVIDER_KEY", {
    strategy: "RANDOM",
    eligible_count: 0,
    failure: "NO_ENABLED_KEY",
  }),
  common(10, "PATCH_EVALUATED", "REQUEST_PATCH", {
    provider_id: 7,
    request_contract: "RESPONSES",
    applicability: "SUPPORTED",
    model_id: 12,
    suffix: "beta",
    suffix_truncated: false,
    suffix_original_bytes: 4,
    executable: true,
    relevant_layer_count: 2,
    applied_count: 1,
    overridden_count: 1,
    conflict_count: 0,
    failure: null,
  }),
  common(11, "PATCH_LAYER", "REQUEST_PATCH", {
    variant_id: 21,
    applicability: "SUPPORTED",
    origin: "PROVIDER_SUFFIX",
    status: "EFFECTIVE",
    rule_count: 2,
    enabled: true,
    tombstone: false,
  }),
  common(12, "PATCH_RULE_APPLIED", "REQUEST_PATCH", {
    variant_id: 21,
    rule_id: 31,
    origin: "PROVIDER_SUFFIX",
    placement: "HEADER",
    target: "x-safe-header",
    target_truncated: false,
    target_original_bytes: 13,
    action: "SET",
    application_order: 1,
  }),
  common(13, "PATCH_RULE_OVERRIDDEN", "REQUEST_PATCH", {
    variant_id: 20,
    rule_id: 30,
    origin: "PROVIDER_BASE",
    placement: "QUERY",
    target: "safe_field",
    target_truncated: false,
    target_original_bytes: 10,
    action: "REMOVE",
    effective_rule_id: 31,
  }),
  common(14, "PATCH_CONFLICT", "REQUEST_PATCH", {
    lower_variant_id: 20,
    lower_rule_id: 30,
    lower_origin: "PROVIDER_BASE",
    higher_variant_id: 21,
    higher_rule_id: 31,
    higher_origin: "MODEL_SUFFIX",
    placement: "BODY",
    lower_target: "/safe",
    lower_target_truncated: false,
    lower_target_original_bytes: 5,
    higher_target: "/safe/child",
    higher_target_truncated: false,
    higher_target_original_bytes: 11,
    target_relation: "LOWER_ANCESTOR_OF_HIGHER",
  }),
  common(15, "TRANSFORM_SEGMENT_SUMMARIZED", "TRANSFORM", {
    segment: "REQUEST",
    total_fact_count: 40,
    internal_retained_count: 32,
    internal_dropped_count: 8,
    issue_group_retained_count: 1,
    omitted_fatal_issue_fact_count: 0,
    omitted_reject_issue_fact_count: 0,
    omitted_major_loss_issue_fact_count: 2,
    omitted_observation_degraded_issue_fact_count: 1,
    omitted_minor_loss_issue_fact_count: 3,
    passthrough_count: 10,
    lossless_count: 20,
    controlled_loss_minor_count: 6,
    controlled_loss_major_count: 2,
    explicit_reject_count: 0,
    fatal_error_count: 0,
    observation_degraded_count: 2,
    highest_outcome: "CONTROLLED_LOSS_MAJOR",
  }, 15, "transform"),
  common(16, "TRANSFORM_ISSUE_GROUPED", "TRANSFORM", {
    segment: "REQUEST",
    phase: "REQUEST_ENCODE",
    semantic_unit: "TOOL_DEFINITIONS",
    outcome: "CONTROLLED_LOSS_MAJOR",
    action: "DROP",
    reason_code: "UNSUPPORTED_TOOL_DEFINITIONS",
    occurrence_count: 2,
    first_internal_sequence: 7,
    failure_origin: null,
  }, 15, "transform"),
  common(17, "USAGE_OBSERVATION_DEGRADED", "USAGE", {
    reason: "EXPECTED_FIELD_MISSING",
    affected_fields: ["token.cache_read", "reasoning_output_tokens"],
  }),
  common(18, "BILLING_DECISION", "BILLING", {
    reason: "RATE_CARD_NOT_READY",
  }),
  common(19, "COLLECTION_TRUNCATED", "EVIDENCE", {
    limit: 128,
    observed: 300,
    recorded: 127,
    omitted: 173,
    omitted_applied: 20,
    omitted_overridden: 20,
    omitted_conflict: 133,
  }),
];

test("all 19 v3 kinds have exhaustive typed field presentations", () => {
  assert.equal(events.length, 19);
  assert.deepEqual(
    events.map((event) => event.kind),
    [
      "CHANNEL_API_SELECTED",
      "CHANNEL_API_PLANNING_FAILED",
      "ACL_ALLOWED",
      "ACL_DENIED",
      "GOVERNANCE_ADMITTED",
      "GOVERNANCE_REJECTED",
      "GOVERNANCE_FAILED",
      "PROVIDER_KEY_SELECTED",
      "PROVIDER_KEY_SELECTION_FAILED",
      "PATCH_EVALUATED",
      "PATCH_LAYER",
      "PATCH_RULE_APPLIED",
      "PATCH_RULE_OVERRIDDEN",
      "PATCH_CONFLICT",
      "TRANSFORM_SEGMENT_SUMMARIZED",
      "TRANSFORM_ISSUE_GROUPED",
      "USAGE_OBSERVATION_DEGRADED",
      "BILLING_DECISION",
      "COLLECTION_TRUNCATED",
    ],
  );

  for (const event of events) {
    const fields = diagnosticFields(event);
    assert.ok(Array.isArray(fields));
    assert.equal(typeof diagnosticKindIsProblem(event.kind), "boolean");
    if (event.kind !== "GOVERNANCE_ADMITTED") assert.ok(fields.length > 0);
    for (const field of fields) {
      assert.equal(typeof field.label, "string");
      assert.ok("value" in field);
    }
  }
  assert.equal(diagnosticKindIsProblem("BILLING_DECISION", "MODEL_FREE"), false);
  assert.equal(
    diagnosticKindIsProblem("BILLING_DECISION", "CREDIT_BALANCE_EXHAUSTED"),
    true,
  );
});

test("Timeline sorts elapsed time then sequence and removes only exact duplicates", () => {
  const duplicate = { ...events[0], detail: { ...events[0].detail } };
  const equalTimes = [events[1], events[0], duplicate];
  const rendered = diagnosticTimelineEvents(equalTimes);
  assert.deepEqual(rendered.map((event) => event.sequence), [1, 2]);
  assert.deepEqual(rendered.map((event) => event.occurred_after_ms), [5, 5]);

  const distinctIssue = {
    ...events[15],
    detail: { ...events[15].detail, reason_code: "UNKNOWN_SEMANTIC_UNIT" },
  };
  assert.deepEqual(
    diagnosticTimelineEvents([events[15], distinctIssue]).map(
      (event) => event.detail.reason_code,
    ),
    ["UNSUPPORTED_TOOL_DEFINITIONS", "UNKNOWN_SEMANTIC_UNIT"],
  );
});

test("Unified entries keep lifecycle anchors separate from persisted events", () => {
  const entries = diagnosticTimelineEntries(
    [
      { key: "received", afterMs: 5 },
      { key: "completed", afterMs: 20 },
    ],
    [events[1], events[0]],
  );
  assert.deepEqual(
    entries.map((entry) =>
      entry.type === "lifecycle"
        ? `${entry.type}:${entry.anchor.key}`
        : `${entry.type}:${entry.event.sequence}`,
    ),
    ["lifecycle:received", "event:1", "event:2", "lifecycle:completed"],
  );
});

test("Patch projection is typed, includes truncation, and preserves event order", () => {
  const projected = patchDiagnosticEvents(events);
  assert.deepEqual(
    projected.map((event) => event.sequence),
    [10, 11, 12, 13, 14, 19],
  );
  assert.deepEqual(
    patchEventsByKind(projected, ["PATCH_RULE_APPLIED", "PATCH_CONFLICT"]).map(
      (event) => event.kind,
    ),
    ["PATCH_RULE_APPLIED", "PATCH_CONFLICT"],
  );
});

test("Transform projection preserves sequence, segments, and typed omission totals", () => {
  const projected = transformDiagnosticEvents(events);
  assert.deepEqual(
    projected.map((event) => event.sequence),
    [15, 16],
  );
  assert.equal(transformEventsForSegment(projected, "REQUEST").length, 2);
  assert.equal(transformEventsForSegment(projected, "STREAM_RESPONSE").length, 0);
  assert.equal(transformOmittedIssueFactCount(projected[0].detail), 6);
});

test("Transform segment views consume all API context states without recreating wire rules", () => {
  const timeline = (transformContext, timelineEvents = []) => ({
    diagnostics_schema_version: 4,
    request_id: "request-transform",
    event_count: timelineEvents.length,
    has_truncation: false,
    transform_context: transformContext,
    events: timelineEvents,
  });
  const sameWire = transformSegmentViews(
    timeline({
      downstream_protocol: "OPENAI",
      upstream_protocol: "OPENAI",
      request_segment: { segment: "REQUEST", status: "NOT_REQUIRED" },
      response_segment: {
        segment: "NON_STREAM_RESPONSE",
        status: "NOT_REQUIRED",
      },
    }),
  );
  assert.deepEqual(
    sameWire.map(({ segment, status, summary, issues }) => ({
      segment,
      status,
      summary,
      issues,
    })),
    [
      {
        segment: "REQUEST",
        status: "NOT_REQUIRED",
        summary: null,
        issues: [],
      },
      {
        segment: "NON_STREAM_RESPONSE",
        status: "NOT_REQUIRED",
        summary: null,
        issues: [],
      },
    ],
  );

  const unknown = transformSegmentViews(
    timeline({
      downstream_protocol: "GEMINI",
      upstream_protocol: null,
      request_segment: { segment: "REQUEST", status: "NOT_REACHED" },
      response_segment: { segment: null, status: "NOT_REACHED" },
    }),
  );
  assert.equal(unknown[1].segment, null);
  assert.equal(unknown[1].status, "NOT_REACHED");

  const losslessSummary = {
    ...events[14],
    detail: {
      ...events[14].detail,
      total_fact_count: 1,
      internal_retained_count: 1,
      internal_dropped_count: 0,
      issue_group_retained_count: 0,
      omitted_fatal_issue_fact_count: 0,
      omitted_reject_issue_fact_count: 0,
      omitted_major_loss_issue_fact_count: 0,
      omitted_observation_degraded_issue_fact_count: 0,
      omitted_minor_loss_issue_fact_count: 0,
      passthrough_count: 0,
      lossless_count: 1,
      controlled_loss_minor_count: 0,
      controlled_loss_major_count: 0,
      explicit_reject_count: 0,
      fatal_error_count: 0,
      observation_degraded_count: 0,
      highest_outcome: "LOSSLESS",
    },
  };
  const crossWire = transformSegmentViews(
    timeline(
      {
        downstream_protocol: "OPENAI",
        upstream_protocol: "ANTHROPIC",
        request_segment: { segment: "REQUEST", status: "OBSERVED" },
        response_segment: {
          segment: "STREAM_RESPONSE",
          status: "EVIDENCE_INCOMPLETE",
        },
      },
      [losslessSummary],
    ),
  );
  assert.equal(crossWire[0].summary.detail.highest_outcome, "LOSSLESS");
  assert.equal(crossWire[0].issues.length, 0);
  assert.equal(crossWire[1].status, "EVIDENCE_INCOMPLETE");
});

test("Drawer integrates a unified responsive diagnostic timeline without raw JSON rendering", async () => {
  const [page, drawer, overview, diagnosticsPanel, card, presentation] =
    await Promise.all([
      readSource("src/pages/record/RecordPage.vue"),
      readSource("src/pages/record/components/RecordDetailDrawer.vue"),
      readSource("src/pages/record/components/RecordOverviewPanel.vue"),
      readSource("src/pages/record/components/RecordDiagnosticsPanel.vue"),
      readSource("src/pages/record/components/DiagnosticEventCard.vue"),
      readSource("src/pages/record/composables/diagnosticPresentation.ts"),
    ]);

  assert.match(page, /useRecordDiagnostics\(t, recordService\)/);
  assert.match(
    page,
    /recordTabRequiresDiagnostics\(parsed\.recordTab\)[\s\S]*diagnostics\.load\(parsed\.selectedRequestId\)/,
  );
  assert.match(page, /diagnostics\.reset\(\)/);
  assert.match(page, /const closeRecord[\s\S]*diagnostics\.reset\(\)/);
  assert.match(page, /router\.replace\(\{ query: buildRecordTabQuery/);

  assert.match(drawer, /isDesktop \? 'right' : 'bottom'/);
  assert.match(drawer, /h-\[calc\(100dvh-0\.5rem\)\]/);
  assert.match(drawer, /TabsTrigger value="overview"/);
  assert.match(drawer, /TabsTrigger value="diagnostics"/);
  assert.match(drawer, /TabsTrigger value="payload"/);
  assert.equal((drawer.match(/class="overflow-y-auto"/g) || []).length, 2);
  assert.match(drawer, /RecordOverviewPanel/);
  assert.match(drawer, /RecordDiagnosticsPanel/);
  assert.match(drawer, /RecordPayloadPanel/);
  assert.match(diagnosticsPanel, /diagnosticTimelineEntries/);
  assert.match(diagnosticsPanel, /lifecycleAnchors/);
  assert.match(diagnosticsPanel, /DiagnosticEventCard/);
  assert.doesNotMatch(diagnosticsPanel, /Tabs(?:List|Trigger|Content)/);
  assert.match(overview, /first_token_after_ms/);
  assert.match(overview, /billingRows/);
  assert.doesNotMatch(overview, /version_no|providerCredentialId/);
  assert.match(diagnosticsPanel, /diagnostics\.has_truncation/);
  assert.match(diagnosticsPanel, /data-diagnostic-entry/);
  assert.match(diagnosticsPanel, /entry\.type === 'lifecycle'/);
  assert.match(card, /diagnosticFields\(props\.event\)/);
  assert.match(card, /event\.summary/);
  assert.doesNotMatch(
    `${diagnosticsPanel}\n${card}`,
    /JSON\.stringify|<pre|v-html|value_json|raw_error|sha256|payload_preview/i,
  );
  assert.match(presentation, /diagnosticTimelineEvents/);
  assert.match(presentation, /occurred_after_ms/);
  assert.doesNotMatch(presentation, /value_json|raw_error/);
});

test("every locale covers tab, state, kind, field, and enum renderers", async () => {
  const locales = await Promise.all(
    ["en", "zh"].map((locale) =>
      readSource(`src/i18n/locales/${locale}/messages.json`).then(JSON.parse),
    ),
  );
  for (const messages of locales) {
    const diagnostics = messages.recordPage.diagnostics;
    assert.ok(messages.recordPage.detail.tabs.overview);
    assert.ok(messages.recordPage.detail.tabs.timeline);
    assert.ok(messages.recordPage.detail.tabs.patch);
    assert.ok(messages.recordPage.detail.tabs.transform);
    assert.ok(diagnostics.loading);
    assert.ok(diagnostics.errorTitle);
    assert.ok(diagnostics.truncatedWarning);
    assert.ok(diagnostics.timeline.title);
    assert.ok(diagnostics.timeline.emptyTitle);
    assert.ok(diagnostics.decisions.emptyTitle);
    assert.ok(diagnostics.patch.emptyTitle);
    assert.ok(diagnostics.transform.title);
    for (const status of [
      "NOT_REACHED",
      "NOT_REQUIRED",
      "OBSERVED",
      "EVIDENCE_INCOMPLETE",
    ]) {
      assert.ok(diagnostics.transform.status[status].label);
      assert.ok(diagnostics.transform.status[status].description);
    }
    for (const event of events) {
      assert.ok(diagnostics.kinds[event.kind], event.kind);
      assert.ok(diagnostics.enum[event.scope], event.scope);
      assert.ok(diagnostics.enum[event.stage], event.stage);
      for (const field of diagnosticFields(event)) {
        assert.ok(diagnostics.fields[field.label], field.label);
        if (field.enumValue && field.value != null) {
          assert.ok(diagnostics.enum[field.value], String(field.value));
        }
      }
    }
  }
});
