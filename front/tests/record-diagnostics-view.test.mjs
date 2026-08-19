import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  diagnosticFields,
  diagnosticKindIsProblem,
  patchDiagnosticEvents,
  patchEventsByKind,
  timelineDecisionEvents,
} from "../src/pages/record/composables/diagnosticPresentation.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

const common = (sequence, kind, scope, detail, occurredAfterMs = sequence) => ({
  sequence,
  scope,
  stage: "patch",
  kind,
  event_schema_version: 1,
  occurred_after_ms: occurredAfterMs,
  summary: `summary-${kind}`,
  summary_truncated: false,
  summary_original_bytes: 10,
  detail,
});

const events = [
  common(1, "SOURCE_SELECTED", "SOURCE", {
    mode: "INHERIT_ALL",
    downstream_protocol: "OPENAI",
    reason: "PROTOCOL_MATCH",
    source_id: 11,
    total_count: 3,
    eligible_count: 2,
    protocol_match_count: 1,
  }, 5),
  common(2, "SOURCE_SELECTION_FAILED", "SOURCE", {
    mode: "EXPLICIT",
    downstream_protocol: "GEMINI",
    failure: "NO_PROTOCOL_MATCH",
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
    dimension: "DAILY_BUDGET",
    limit: 200,
    observed: 201,
    currency: "USD",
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
    source_id: 11,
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
    origin: "SOURCE_SUFFIX",
    status: "EFFECTIVE",
    rule_count: 2,
    enabled: true,
    tombstone: false,
  }),
  common(12, "PATCH_RULE_APPLIED", "REQUEST_PATCH", {
    variant_id: 21,
    rule_id: 31,
    origin: "SOURCE_SUFFIX",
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
    origin: "SOURCE_BASE",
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
    lower_origin: "SOURCE_BASE",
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
  common(15, "COLLECTION_TRUNCATED", "EVIDENCE", {
    limit: 256,
    observed: 300,
    recorded: 256,
    omitted: 44,
    omitted_applied: 20,
    omitted_overridden: 20,
    omitted_conflict: 4,
  }),
];

test("all 15 v1 kinds have exhaustive typed field presentations", () => {
  assert.equal(events.length, 15);
  assert.deepEqual(
    events.map((event) => event.kind),
    [
      "SOURCE_SELECTED",
      "SOURCE_SELECTION_FAILED",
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
});

test("Timeline preserves API sequence even when elapsed times are equal", () => {
  const equalTimes = [events[1], events[0]];
  const rendered = timelineDecisionEvents(equalTimes);
  assert.equal(rendered, equalTimes);
  assert.deepEqual(rendered.map((event) => event.sequence), [2, 1]);
  assert.deepEqual(rendered.map((event) => event.occurred_after_ms), [5, 5]);
});

test("Patch projection is typed, includes truncation, and preserves event order", () => {
  const projected = patchDiagnosticEvents(events);
  assert.deepEqual(
    projected.map((event) => event.sequence),
    [10, 11, 12, 13, 14, 15],
  );
  assert.deepEqual(
    patchEventsByKind(projected, ["PATCH_RULE_APPLIED", "PATCH_CONFLICT"]).map(
      (event) => event.kind,
    ),
    ["PATCH_RULE_APPLIED", "PATCH_CONFLICT"],
  );
});

test("Drawer integrates complete responsive panels without raw JSON rendering", async () => {
  const [page, drawer, overview, timeline, patch, card, presentation] =
    await Promise.all([
      readSource("src/pages/record/RecordPage.vue"),
      readSource("src/pages/record/components/RecordDetailDrawer.vue"),
      readSource("src/pages/record/components/RecordOverviewPanel.vue"),
      readSource("src/pages/record/components/RecordTimelinePanel.vue"),
      readSource("src/pages/record/components/RecordPatchPanel.vue"),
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
  assert.match(drawer, /TabsTrigger value="timeline"/);
  assert.match(drawer, /TabsTrigger value="patch"/);
  assert.equal((drawer.match(/class="overflow-y-auto"/g) || []).length, 3);
  assert.match(drawer, /RecordOverviewPanel/);
  assert.match(drawer, /RecordTimelinePanel/);
  assert.match(drawer, /RecordPatchPanel/);

  for (const section of ["identity", "request", "target", "upstream", "outcome", "timing", "usage", "cost"]) {
    assert.match(overview, new RegExp(`sections\\.${section}`));
  }
  assert.match(overview, /copyValue/);
  assert.match(overview, /missingReason/);
  assert.match(timeline, /lifecycle\.synthesized/);
  assert.match(timeline, /v-for="event in decisionEvents"/);
  assert.doesNotMatch(timeline, /\.sort\(/);
  for (const section of ["evaluation", "layers", "applied", "overridden", "conflicts", "truncation"]) {
    assert.match(patch, new RegExp(`key: "${section}"`));
  }
  assert.match(patch, /patch\.emptyTitle/);
  assert.match(patch, /diagnostics\.has_truncation/);
  assert.match(card, /diagnosticFields\(props\.event\)/);
  assert.match(card, /event\.summary/);
  assert.doesNotMatch(`${timeline}\n${patch}\n${card}`, /JSON\.stringify|<pre|v-html/);
  assert.doesNotMatch(presentation, /summary\.(?:match|split)|value_json|raw_error/);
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
    assert.ok(diagnostics.loading);
    assert.ok(diagnostics.errorTitle);
    assert.ok(diagnostics.truncatedWarning);
    assert.ok(diagnostics.decisions.emptyTitle);
    assert.ok(diagnostics.patch.emptyTitle);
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
