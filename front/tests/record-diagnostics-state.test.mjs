import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { useRecordDiagnostics } from "../src/pages/record/composables/useRecordDiagnostics.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

const deferred = () => {
  let resolve;
  let reject;
  const promise = new Promise((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, resolve, reject };
};

const timeline = (requestId, events = []) => ({
  diagnostics_schema_version: 3,
  request_id: requestId,
  event_count: events.length,
  has_truncation: false,
  transform_context: {
    downstream_protocol: "OPENAI",
    upstream_protocol: "OPENAI",
    request_segment: { segment: "REQUEST", status: "NOT_REQUIRED" },
    response_segment: {
      segment: "NON_STREAM_RESPONSE",
      status: "NOT_REQUIRED",
    },
  },
  events,
});

test("Unified diagnostics timeline shares one in-flight request and caches a zero-event result", async () => {
  const pending = deferred();
  const calls = [];
  const state = useRecordDiagnostics((key) => key, {
    getRequestRecordDiagnostics: (requestId) => {
      calls.push(requestId);
      return pending.promise;
    },
  });

  const timelineLoad = state.load("request-a");
  const patchLoad = state.load("request-a");
  const transformLoad = state.load("request-a");
  assert.equal(timelineLoad, patchLoad);
  assert.equal(timelineLoad, transformLoad);
  assert.deepEqual(calls, ["request-a"]);
  assert.equal(state.loading.value, true);

  pending.resolve(timeline("request-a"));
  await timelineLoad;
  assert.equal(state.loading.value, false);
  assert.equal(state.error.value, null);
  assert.equal(state.diagnostics.value.event_count, 0);

  await state.load("request-a");
  assert.deepEqual(calls, ["request-a"]);
});

test("diagnostics errors stay shared until an explicit retry succeeds", async () => {
  let attempts = 0;
  const state = useRecordDiagnostics((key) => key, {
    getRequestRecordDiagnostics: async (requestId) => {
      attempts += 1;
      if (attempts === 1) throw new Error("temporary diagnostics failure");
      return timeline(requestId);
    },
  });

  await state.load("request-a");
  assert.equal(state.error.value, "temporary diagnostics failure");
  assert.equal(state.diagnostics.value, null);
  await state.load("request-a");
  assert.equal(attempts, 1);

  await state.retry();
  assert.equal(attempts, 2);
  assert.equal(state.error.value, null);
  assert.equal(state.diagnostics.value.request_id, "request-a");
});

test("request switches discard late diagnostics responses", async () => {
  const requestA = deferred();
  const requestB = deferred();
  const state = useRecordDiagnostics((key) => key, {
    getRequestRecordDiagnostics: (requestId) =>
      requestId === "request-a" ? requestA.promise : requestB.promise,
  });

  const staleLoad = state.load("request-a");
  const activeLoad = state.load("request-b");
  assert.equal(state.activeRequestId.value, "request-b");
  assert.equal(state.diagnostics.value, null);

  requestB.resolve(timeline("request-b"));
  await activeLoad;
  requestA.resolve(timeline("request-a"));
  await staleLoad;

  assert.equal(state.activeRequestId.value, "request-b");
  assert.equal(state.diagnostics.value.request_id, "request-b");
  assert.equal(state.loading.value, false);
});

test("reset discards a late response without writing closed Drawer state", async () => {
  const pending = deferred();
  const state = useRecordDiagnostics((key) => key, {
    getRequestRecordDiagnostics: () => pending.promise,
  });

  const load = state.load("request-a");
  state.reset();
  pending.resolve(timeline("request-a"));
  await load;

  assert.equal(state.activeRequestId.value, "");
  assert.equal(state.loading.value, false);
  assert.equal(state.error.value, null);
  assert.equal(state.diagnostics.value, null);
});

test("diagnostics keeps top-level tabs while removing the nested timeline tabs", async () => {
  const [service, types, page, drawer, diagnosticsPanel, tabs, list, trigger, content] = await Promise.all([
    readSource("src/services/records.ts"),
    readSource("src/services/types/records.ts"),
    readSource("src/pages/record/RecordPage.vue"),
    readSource("src/pages/record/components/RecordDetailDrawer.vue"),
    readSource("src/pages/record/components/RecordDiagnosticsPanel.vue"),
    readSource("src/components/ui/tabs/Tabs.vue"),
    readSource("src/components/ui/tabs/TabsList.vue"),
    readSource("src/components/ui/tabs/TabsTrigger.vue"),
    readSource("src/components/ui/tabs/TabsContent.vue"),
  ]);

  assert.match(
    service,
    /request-records\/\$\{encodeURIComponent\(requestId\)\}\/diagnostics/,
  );
  assert.match(types, /export type RequestDiagnosticEvent =/);
  for (const kind of [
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
  ]) {
    assert.match(types, new RegExp(`"${kind}"`));
  }
  assert.match(types, /target: string/);
  assert.match(types, /diagnostics_schema_version: 4/);
  assert.match(types, /event_schema_version: 4/);
  assert.match(types, /transform_context: TransformContext/);
  assert.match(types, /limit: 128/);
  assert.doesNotMatch(
    types,
    /value_json|raw_error|arbitrary_context|Record<string|Map</,
  );
  assert.match(page, /useRecordDiagnostics\(t, recordService\)/);
  for (const tab of ["overview", "diagnostics", "payload"]) {
    assert.match(drawer, new RegExp(`TabsTrigger value="${tab}"`));
  }
  assert.match(diagnosticsPanel, /diagnosticTimelineEntries/);
  assert.match(diagnosticsPanel, /DiagnosticEventCard/);
  assert.doesNotMatch(diagnosticsPanel, /Tabs(?:List|Trigger|Content)/);
  assert.match(
    page,
    /recordTabRequiresDiagnostics\(parsed\.recordTab\)[\s\S]*diagnostics\.load\(parsed\.selectedRequestId\)/,
  );
  assert.doesNotMatch(page, /openRecord[\s\S]{0,300}diagnostics\.load/);
  assert.match(
    page,
    /normalizeInvalidTab[\s\S]*query\.record_tab = "overview"[\s\S]*router\.replace/,
  );

  assert.match(tabs, /TabsRoot/);
  assert.match(list, /TabsList/);
  assert.match(trigger, /TabsTrigger/);
  assert.match(trigger, /data-\[state=active\]/);
  assert.match(trigger, /focus-visible:ring-2/);
  assert.match(trigger, /min-h-9/);
  assert.match(content, /TabsContent/);
  assert.match(content, /focus-visible:ring-2/);
});
