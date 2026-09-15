import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createPinia, setActivePinia } from "pinia";

import { useRecordDetail } from "../src/pages/record/composables/useRecordDetail.ts";
import { useRecordList } from "../src/pages/record/composables/useRecordList.ts";
import { createRecordDrawerCloseGate } from "../src/pages/record/composables/recordDrawer.ts";
import {
  DEFAULT_RECORD_FILTERS,
  DEFAULT_PAYLOAD_ROUTE_MODE,
  DEFAULT_PAYLOAD_ROUTE_STAGE,
  buildClosedRecordQuery,
  buildOpenRecordLocation,
  buildPayloadAnalysisQuery,
  buildRecordListParams,
  buildRecordTabQuery,
  mergeRecordFiltersIntoQuery,
  parseRecordRouteState,
  recordListRouteMatches,
  recordTabRequiresDiagnostics,
} from "../src/pages/record/composables/useRecordQuery.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");
const item = (request_id) => ({ identity: { request_id } });

test("typed filters map to the fixed API surface with numbered pagination", () => {
  const parsed = parseRecordRouteState({
    filter_request_id: "018f0f55-1111-7111-8111-111111111111",
    client_request_id: "caller-7",
    provider_id: "8",
    operation: "GENERATION",
    status: "ERROR",
    stream_mode: "STREAMING",
    terminal_stage: "connect",
    visibility: "not_visible",
    received_at_from: "2026-08-19T08:00",
    total_duration_ms_min: "20",
    cursor: "opaque",
    limit: "100",
    search: "retired",
    page: "3",
  });
  const params = buildRecordListParams(parsed.filters, parsed.cursor, parsed.limit);
  assert.equal(params.request_id, "018f0f55-1111-7111-8111-111111111111");
  assert.equal(params.client_request_id, "caller-7");
  assert.equal(params.provider_id, 8);
  assert.equal(params.operation, "GENERATION");
  assert.equal(params.status, "ERROR");
  assert.equal(params.cursor, undefined);
  assert.equal(params.limit, undefined);
  assert.equal(params.page, 1);
  assert.equal(params.page_size, 100);
  assert.equal("search" in params, false);
});

test("int64 usage bounds survive route parsing and API serialization exactly", () => {
  const parsed = parseRecordRouteState({
    known_token_lower_bound_min: "9007199254740993",
    known_token_lower_bound_max: "9223372036854775807",
  });
  const params = buildRecordListParams(parsed.filters);

  assert.equal(params.known_token_lower_bound_min, "9007199254740993");
  assert.equal(params.known_token_lower_bound_max, "9223372036854775807");
  assert.equal(
    parseRecordRouteState({
      known_token_lower_bound_min: "9223372036854775808",
    }).filters.known_token_lower_bound_min,
    "",
  );
});

test("row open, browser Back, and direct deep-link close preserve list query state", () => {
  const query = {
    status: "ERROR",
    cursor: "opaque",
    provider_id: "8",
    unrelated: "kept",
  };
  const open = buildOpenRecordLocation(
    query,
    "018f0f55-1111-7111-8111-111111111111",
    { position: 4 },
  );
  assert.deepEqual(open.query, {
    ...query,
    request_id: "018f0f55-1111-7111-8111-111111111111",
    record_tab: "overview",
  });
  assert.equal(open.state.requestRecordDrawerFromList, true);
  assert.equal(open.state.position, 4);

  assert.deepEqual(buildClosedRecordQuery(open.query), query);
  assert.equal(parseRecordRouteState({ request_id: "direct" }).recordTab, "overview");
  assert.equal(
    parseRecordRouteState({ request_id: "direct", record_tab: "cost" })
      .recordTab,
    "overview",
  );
  assert.equal(
    parseRecordRouteState({ request_id: "direct", record_tab: "timeline" })
      .recordTab,
    "overview",
  );
  assert.equal(
    parseRecordRouteState({ request_id: "direct", record_tab: "patch" })
      .recordTab,
    "overview",
  );
  assert.equal(
    parseRecordRouteState({ request_id: "direct", record_tab: "transform" })
      .recordTab,
    "overview",
  );
  assert.equal(
    parseRecordRouteState({ request_id: "direct", record_tab: "diagnostics" }).recordTab,
    "diagnostics",
  );
  assert.equal(
    parseRecordRouteState({ request_id: "direct", record_tab: "payload" })
      .recordTab,
    "payload",
  );
  assert.equal(
    parseRecordRouteState({ record_tab: "timeline" }).invalidRecordTab,
    true,
  );
  assert.deepEqual(
    buildRecordTabQuery(open.query, "diagnostics"),
    { ...open.query, record_tab: "diagnostics" },
  );
  assert.deepEqual(
    buildRecordTabQuery(open.query, "payload"),
    {
      ...open.query,
      record_tab: "payload",
      payload_stage: DEFAULT_PAYLOAD_ROUTE_STAGE,
      payload_mode: DEFAULT_PAYLOAD_ROUTE_MODE,
    },
  );
  assert.deepEqual(buildRecordTabQuery(query, "overview"), query);
  assert.equal(recordTabRequiresDiagnostics("overview"), false);
  assert.equal(recordTabRequiresDiagnostics("cost"), false);
  assert.equal(recordTabRequiresDiagnostics("diagnostics"), true);
  assert.equal(recordTabRequiresDiagnostics("timeline"), false);
  assert.equal(recordTabRequiresDiagnostics("patch"), false);
  assert.equal(recordTabRequiresDiagnostics("transform"), false);
  assert.equal(recordTabRequiresDiagnostics("payload"), false);
});

test("payload route state is fixed, normalized, retained across tabs, and cleared at lifecycle boundaries", () => {
  const requestId = "018f0f55-2222-7222-8222-222222222222";
  const deepLink = parseRecordRouteState({
    request_id: requestId,
    record_tab: "payload",
    payload_stage: "upstream_response",
    payload_mode: "events",
  });
  assert.equal(deepLink.payloadStage, "upstream_response");
  assert.equal(deepLink.payloadMode, "events");
  assert.equal(deepLink.invalidPayloadParams, false);
  const eventRequestLink = parseRecordRouteState({
    request_id: requestId,
    record_tab: "payload",
    payload_stage: "upstream_request",
    payload_mode: "events",
  });
  assert.equal(eventRequestLink.payloadStage, "upstream_response");
  assert.equal(eventRequestLink.invalidPayloadParams, true);

  const invalid = parseRecordRouteState({
    request_id: requestId,
    record_tab: "payload",
    payload_stage: "UPSTREAM_RESPONSE",
    payload_mode: "raw",
  });
  assert.equal(invalid.payloadStage, DEFAULT_PAYLOAD_ROUTE_STAGE);
  assert.equal(invalid.payloadMode, DEFAULT_PAYLOAD_ROUTE_MODE);
  assert.equal(invalid.invalidPayloadParams, true);
  assert.equal(
    parseRecordRouteState({ payload_stage: "upstream_request" })
      .invalidPayloadParams,
    true,
  );

  const payloadQuery = buildPayloadAnalysisQuery(
    {
      request_id: requestId,
      record_tab: "payload",
      status: "ERROR",
    },
    "downstream_response",
    "search",
  );
  assert.deepEqual(payloadQuery, {
    request_id: requestId,
    record_tab: "payload",
    status: "ERROR",
    payload_stage: "downstream_response",
    payload_mode: "search",
  });
  assert.deepEqual(buildRecordTabQuery(payloadQuery, "overview"), {
    ...payloadQuery,
    record_tab: "overview",
  });
  assert.deepEqual(buildRecordTabQuery(payloadQuery, "payload"), payloadQuery);

  const opened = buildOpenRecordLocation(
    {
      status: "ERROR",
      payload_stage: "upstream_request",
      payload_mode: "compare",
    },
    requestId,
  );
  assert.equal("payload_stage" in opened.query, false);
  assert.equal("payload_mode" in opened.query, false);
  assert.deepEqual(buildClosedRecordQuery(payloadQuery), { status: "ERROR" });
});

test("filter application resets cursor while preserving unrelated route state", () => {
  const filters = { ...DEFAULT_RECORD_FILTERS, status: "ERROR" };
  const query = mergeRecordFiltersIntoQuery(
    { cursor: "old", limit: "20", request_id: "drawer", unrelated: "kept" },
    filters,
  );
  assert.equal(query.cursor, undefined);
  assert.equal(query.limit, undefined);
  assert.equal(query.status, "ERROR");
  assert.equal(query.request_id, "drawer");
  assert.equal(query.unrelated, "kept");
});

test("record list route matching distinguishes a true no-op filter apply", () => {
  const filters = { ...DEFAULT_RECORD_FILTERS, status: "ERROR" };
  assert.equal(recordListRouteMatches({ status: "ERROR" }, filters), true);
  assert.equal(
    recordListRouteMatches({ status: "ERROR", cursor: "older" }, filters),
    true,
  );
  assert.equal(
    recordListRouteMatches(
      { status: "SUCCESS" },
      { ...DEFAULT_RECORD_FILTERS, status: "ERROR" },
    ),
    false,
  );
});

test("list loads numbered snapshot pages and restarts on filter change", async () => {
  setActivePinia(createPinia());
  const calls = [];
  const pages = [
    { items: [item("a")], next_cursor: null, page: 1, page_size: 1, total: 2, snapshot_at: 100 },
    { items: [item("b")], next_cursor: null, page: 2, page_size: 1, total: 2, snapshot_at: 100 },
    { items: [item("error-a")], next_cursor: null, page: 1, page_size: 1, total: 1, snapshot_at: 200 },
  ];
  const list = useRecordList((key) => key, {
    getRequestRecordList: async (params) => {
      calls.push(params);
      return pages.shift();
    },
  });

  await list.loadFirst(DEFAULT_RECORD_FILTERS, "", 1);
  await list.loadNext();
  assert.deepEqual(
    list.records.value.map((entry) => entry.identity.request_id),
    ["b"],
  );
  assert.equal(calls[1].page, 2);
  assert.equal(calls[1].snapshot_at, 100);

  await list.loadFirst({ ...DEFAULT_RECORD_FILTERS, status: "ERROR" }, "", 1);
  assert.deepEqual(
    list.records.value.map((entry) => entry.identity.request_id),
    ["error-a"],
  );
  assert.deepEqual(list.cursorChain.value, []);
});

test("stale numbered pages are discarded after the filter query changes", async () => {
  setActivePinia(createPinia());
  let resolveStaleContinuation;
  const list = useRecordList((key) => key, {
    getRequestRecordList: async (params) => {
      if (params.page === 2) {
        return new Promise((resolve) => {
          resolveStaleContinuation = resolve;
        });
      }
      if (params.status === "ERROR") {
        return { items: [item("new-filter")], next_cursor: null, page: 1, page_size: 1, total: 1, snapshot_at: 200 };
      }
      return { items: [item("old-filter")], next_cursor: null, page: 1, page_size: 1, total: 2, snapshot_at: 100 };
    },
  });

  await list.loadFirst(DEFAULT_RECORD_FILTERS, "", 1);
  const staleContinuation = list.loadNext();
  await list.loadFirst({ ...DEFAULT_RECORD_FILTERS, status: "ERROR" }, "", 1);
  resolveStaleContinuation({
    items: [item("stale-continuation")],
    next_cursor: null,
    page: 2,
    page_size: 1,
    total: 2,
    snapshot_at: 100,
  });
  await staleContinuation;

  assert.deepEqual(
    list.records.value.map((entry) => entry.identity.request_id),
    ["new-filter"],
  );
  assert.equal(list.currentPage.value, 1);
  assert.equal(list.total.value, 1);
});

test("detail loading is independent, keeps errors in place, and retries", async () => {
  let release;
  let attempts = 0;
  const detail = useRecordDetail((key) => key, {
    getRequestRecordDetail: async (requestId) => {
      attempts += 1;
      if (attempts === 1) {
        return new Promise((resolve) => {
          release = () => resolve({ identity: { request_id: requestId } });
        });
      }
      if (attempts === 2) throw new Error("temporary detail failure");
      return { identity: { request_id: requestId } };
    },
  });

  const first = detail.load("request-a");
  assert.equal(detail.loading.value, true);
  release();
  await first;
  assert.equal(detail.record.value.identity.request_id, "request-a");

  await detail.load("request-b");
  assert.equal(detail.error.value, "temporary detail failure");
  assert.equal(detail.record.value, null);
  await detail.retry();
  assert.equal(detail.error.value, null);
  assert.equal(detail.record.value.identity.request_id, "request-b");
});

test("Drawer close requests are one-shot until a new open cycle", () => {
  let closeCount = 0;
  const gate = createRecordDrawerCloseGate(() => {
    closeCount += 1;
  });

  assert.equal(gate.requestClose(), true);
  assert.equal(gate.requestClose(), false);
  assert.equal(closeCount, 1);
  gate.reset();
  assert.equal(gate.requestClose(), true);
  assert.equal(closeCount, 2);
});

test("Record page implements push/back restoration and the responsive three-tab Drawer", async () => {
  const [page, drawer, overview, payload] = await Promise.all([
    readSource("src/pages/record/RecordPage.vue"),
    readSource("src/pages/record/components/RecordDetailDrawer.vue"),
    readSource("src/pages/record/components/RecordOverviewPanel.vue"),
    readSource("src/pages/record/components/RecordPayloadPanel.vue"),
  ]);
  assert.match(page, /router\.push\(buildOpenRecordLocation/);
  assert.match(page, /requestRecordDrawerFromList === true[\s\S]*router\.back\(\)/);
  assert.match(page, /router\.replace\(\{ query: buildClosedRecordQuery/);
  assert.match(
    page,
    /forceListRefresh \|\| !matchesCache[\s\S]*applyRouteState\(\{ forceListRefresh: true \}\)/,
  );
  assert.match(
    page,
    /recordListRouteMatches\(route\.query, draftFilters\)[\s\S]*router\.replace\(\{ query \}\)[\s\S]*if \(refreshUnchangedQuery\)[\s\S]*loadFirst/,
  );
  assert.match(page, /nextTick\(\)[\s\S]*scrollTo/);
  assert.match(page, /store\.scrollPosition/);
  assert.match(drawer, /useMediaQuery\("\(min-width: 768px\)"\)/);
  assert.match(drawer, /isDesktop \? 'right' : 'bottom'/);
  assert.match(drawer, /100dvh/);
  assert.match(drawer, /@update:open="handleOpenChange"/);
  assert.match(drawer, /@click="requestClose"/);
  assert.match(drawer, /TabsTrigger value="overview"/);
  assert.match(drawer, /TabsTrigger value="diagnostics"/);
  assert.match(drawer, /TabsTrigger value="payload"/);
  assert.match(drawer, /RecordDiagnosticsPanel/);
  assert.match(drawer, /RecordPayloadPanel/);
  assert.match(drawer, /:detail-loading="detailLoading"/);
  assert.match(drawer, /:detail-error="detailError"/);
  assert.match(drawer, /@retry-detail="\$emit\('retry-detail'\)"/);
  assert.match(drawer, /overflow-x-auto/);
  assert.match(payload, /PayloadAnalysisWorkbench/);
  assert.doesNotMatch(payload, /PayloadStageMatrix/);
  assert.match(payload, /min-h-0 flex-1 flex-col/);
  assert.doesNotMatch(payload, /captureAxis|readAxis|analysisAxis/);
  assert.doesNotMatch(payload, /<a\b/i);
  assert.match(overview, /billingRows/);
  assert.doesNotMatch(overview, /Timeline|Payload|record_tab/);
});

test("stage-aware and six-tab Drawer keys exist in every locale", async () => {
  const locales = await Promise.all(
    ["en", "zh"].map((locale) =>
      readSource(`src/i18n/locales/${locale}/messages.json`).then(JSON.parse),
    ),
  );
  for (const messages of locales) {
    assert.ok(messages.recordPage.cursor.continue);
    assert.ok(messages.recordPage.detail.sections.identity);
    assert.ok(messages.recordPage.detail.tabs.overview);
    assert.ok(messages.recordPage.detail.tabs.cost);
    assert.ok(messages.recordPage.detail.tabs.timeline);
    assert.ok(messages.recordPage.detail.tabs.patch);
    assert.ok(messages.recordPage.detail.tabs.transform);
    assert.ok(messages.recordPage.detail.tabs.payload);
    assert.ok(messages.recordPage.payload.modelsNotApplicableTitle);
    assert.ok(messages.recordPage.payload.stages.downstreamRequest.notFormed);
    assert.ok(messages.recordPage.payload.stages.upstreamRequest.notFormed);
    assert.ok(messages.recordPage.payload.stages.upstreamResponse.notFormed);
    assert.ok(messages.recordPage.payload.stages.downstreamResponse.notFormed);
    assert.ok(messages.recordPage.payload.actual.modes.NOT_FORMED);
    assert.ok(messages.recordPage.payload.actual.modes.NON_STREAMING);
    assert.ok(messages.recordPage.payload.actual.modes.STREAMING);
    assert.ok(messages.recordPage.payload.comparison.equal);
    assert.ok(messages.recordPage.payload.comparison.different);
    assert.ok(messages.recordPage.payload.empty.inconsistentTitle);
    assert.ok(messages.recordPage.payload.partialPrefixTitle);
    for (const reason of [
      "EXECUTION_INTERRUPTED",
      "CLIENT_CANCELLED",
      "TIMEOUT",
      "BODY_LIMIT_EXCEEDED",
      "CAPTURE_CAPACITY_EXHAUSTED",
      "CAPTURE_STORAGE_INTERRUPTED",
      "SHUTDOWN_INTERRUPTED",
    ]) {
      assert.ok(messages.recordPage.payload.partialReasons[reason]);
    }
    assert.ok(messages.recordPage.payload.preview.formattedJson);
    assert.ok(messages.recordPage.payload.downloadOnly.tooLarge);
    assert.ok(messages.recordPage.diagnostics.lifecycle.synthesized);
    assert.ok(messages.recordPage.diagnostics.decisions.emptyTitle);
    assert.ok(messages.recordPage.diagnostics.patch.emptyTitle);
    assert.ok(messages.recordPage.diagnostics.transform.title);
    assert.ok(messages.recordPage.value.notFormedAtStage);
    assert.ok(messages.recordPage.value.unavailable);
  }
});
