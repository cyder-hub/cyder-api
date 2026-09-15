import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  payloadModeUnavailableReason,
  payloadReadEligibility,
} from "../src/pages/record/payload-analysis/workbench.ts";
import {
  TEXT_INLINE_MAX_BYTES,
  createTextInspectWorkerAnalyzer,
} from "../src/pages/record/payload-analysis/text/adapter.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");
const artifact = (kind, overrides = {}) => ({
  artifact_kind: kind,
  capture_outcome: "COMPLETE",
  partial_reason: null,
  failure_code: null,
  body_representation: "EXACT_APPLICATION_BODY_V1",
  storage_format: "GZIP_V1",
  content_type: "JSON",
  content_encoding: "IDENTITY",
  original_size_bytes: 18,
  stored_size_bytes: 38,
  content_sha256: "content",
  object_sha256: "object",
  storage_backend: "LOCAL",
  object_state: "PRESENT",
  captured_at: 1,
  object_state_updated_at: 1,
  last_verified_at: null,
  ...overrides,
});
const metadata = (artifacts, overrides = {}) => ({
  artifact_schema_version: 4,
  request_id: "request-a",
  actual_response_mode: "NON_STREAMING",
  downstream_http_status: 200,
  artifacts,
  ...overrides,
});
const record = (downstream = "OPENAI", upstream = "OPENAI") => ({
  request: { downstream_protocol: downstream },
  target: upstream ? { source: { upstream_protocol: upstream } } : null,
});
const availability = (overrides = {}) =>
  payloadModeUnavailableReason({
    mode: "inspect",
    stage: "downstream_request",
    metadata: metadata([artifact("DOWNSTREAM_REQUEST")]),
    record: record(),
    searchLiteral: "needle",
    searchScope: "stage",
    eventDirection: "upstream",
    ...overrides,
  });

test("stage readability keeps every capture, object, representation, and size state explicit", () => {
  assert.equal(payloadReadEligibility(null), "not-formed");
  assert.equal(
    payloadReadEligibility(artifact("DOWNSTREAM_REQUEST", { capture_outcome: "FAILED" })),
    "capture-failed",
  );
  for (const object_state of ["NOT_CREATED", "MISSING", "CORRUPT"]) {
    assert.equal(
      payloadReadEligibility(artifact("DOWNSTREAM_REQUEST", { object_state })),
      "object-not-present",
    );
  }
  assert.equal(
    payloadReadEligibility(artifact("DOWNSTREAM_REQUEST", { content_encoding: "GZIP" })),
    "source-encoded",
  );
  assert.equal(
    payloadReadEligibility(artifact("DOWNSTREAM_REQUEST", { original_size_bytes: null })),
    "size-unavailable",
  );
  assert.equal(payloadReadEligibility(artifact("DOWNSTREAM_REQUEST")), "inspect-json");
  assert.equal(
    payloadReadEligibility(artifact("DOWNSTREAM_REQUEST", { content_type: "TEXT" })),
    "inspect-text",
  );
  assert.equal(
    payloadReadEligibility(
      artifact("DOWNSTREAM_REQUEST", {
        content_type: "TEXT",
        original_size_bytes: TEXT_INLINE_MAX_BYTES + 1,
      }),
    ),
    "search-download",
  );
  for (const content_type of ["BINARY", "UNKNOWN"]) {
    assert.equal(
      payloadReadEligibility(artifact("DOWNSTREAM_REQUEST", { content_type })),
      "download-only",
    );
  }
  assert.equal(
    payloadReadEligibility(
      artifact("DOWNSTREAM_REQUEST", {
        capture_outcome: "PARTIAL",
        partial_reason: "TIMEOUT",
      }),
    ),
    "inspect-json",
  );
});

test("mode availability covers inspect, same/cross-wire compare, search, and streaming events", () => {
  assert.equal(availability(), null);
  assert.equal(
    availability({
      metadata: metadata([
        artifact("DOWNSTREAM_REQUEST", {
          content_type: "TEXT",
          original_size_bytes: TEXT_INLINE_MAX_BYTES + 1,
        }),
      ]),
    }),
    "inspect-size-limit",
  );
  assert.equal(
    availability({
      mode: "compare",
      metadata: metadata([
        artifact("DOWNSTREAM_REQUEST"),
        artifact("UPSTREAM_REQUEST"),
      ]),
      record: record("OPENAI", "ANTHROPIC"),
    }),
    null,
  );
  assert.equal(availability({ mode: "compare", record: record("OPENAI", null) }), "upstream-wire-unavailable");
  assert.equal(availability({ mode: "search", searchLiteral: "" }), "search-query-required");
  assert.equal(
    availability({
      mode: "search",
      metadata: metadata([artifact("DOWNSTREAM_REQUEST", { content_type: "BINARY" })]),
    }),
    "no-readable-stage",
  );
  assert.equal(availability({ mode: "events" }), "response-not-streaming");
  assert.equal(
    availability({
      mode: "events",
      stage: "upstream_response",
      metadata: metadata(
        [artifact("UPSTREAM_RESPONSE", { content_type: "TEXT" })],
        { actual_response_mode: "STREAMING" },
      ),
    }),
    null,
  );
});

test("text inspect is fatal UTF-8, split-safe, and exact at the 2 MiB boundary", () => {
  const descriptor = {
    streamId: "DOWNSTREAM_REQUEST",
    artifactKind: "DOWNSTREAM_REQUEST",
    artifactPathKind: "downstream-request",
    captureOutcome: "COMPLETE",
    objectState: "PRESENT",
    contentType: "TEXT",
    contentEncoding: "IDENTITY",
    expectedApplicationBytes: 8,
  };
  const setup = createTextInspectWorkerAnalyzer(
    { mode: "inspect", stage: "DOWNSTREAM_REQUEST" },
    [descriptor],
  );
  const bytes = new TextEncoder().encode("ab😀cd");
  setup.analyzer.push(descriptor.streamId, bytes.slice(0, 4).buffer);
  setup.analyzer.push(descriptor.streamId, bytes.slice(4).buffer);
  const terminal = setup.analyzer.finishStream(descriptor.streamId);
  assert.equal(terminal.result.text, "ab😀cd");
  assert.equal(terminal.result.readVerified, true);

  const atLimit = createTextInspectWorkerAnalyzer(
    { mode: "inspect", stage: "DOWNSTREAM_REQUEST" },
    [{ ...descriptor, expectedApplicationBytes: TEXT_INLINE_MAX_BYTES }],
  );
  assert.equal(atLimit.initialTerminal, null);
  const exact = new Uint8Array(TEXT_INLINE_MAX_BYTES).fill(0x61);
  assert.equal(atLimit.analyzer.push(descriptor.streamId, exact.buffer), null);
  assert.equal(atLimit.analyzer.finishStream(descriptor.streamId).completion, "complete");

  const over = createTextInspectWorkerAnalyzer(
    { mode: "inspect", stage: "DOWNSTREAM_REQUEST" },
    [{ ...descriptor, expectedApplicationBytes: TEXT_INLINE_MAX_BYTES + 1 }],
  );
  assert.equal(over.initialTerminal.completion, "resource-stop");
  assert.equal(over.initialTerminal.stopReason, "text-inline-limit");

  const invalid = createTextInspectWorkerAnalyzer(
    { mode: "inspect", stage: "DOWNSTREAM_REQUEST" },
    [{ ...descriptor, expectedApplicationBytes: 2 }],
  );
  assert.equal(
    invalid.analyzer.push(descriptor.streamId, new Uint8Array([0xc3, 0x28]).buffer).stopReason,
    "invalid-utf8",
  );
});

test("Record Payload UI is a responsive single workbench with local Drawer sizing and perceptible states", async () => {
  const [page, drawer, panel, matrix, workbench, result, sharedDrawer] = await Promise.all([
    readSource("src/pages/record/RecordPage.vue"),
    readSource("src/pages/record/components/RecordDetailDrawer.vue"),
    readSource("src/pages/record/components/RecordPayloadPanel.vue"),
    readSource("src/pages/record/components/payload/PayloadStageMatrix.vue"),
    readSource("src/pages/record/components/payload/PayloadAnalysisWorkbench.vue"),
    readSource("src/pages/record/components/payload/PayloadAnalysisResult.vue"),
    readSource("src/components/ui/drawer/DrawerContent.vue"),
  ]);
  assert.match(drawer, /data-\[vaul-drawer-direction=right\]:w-\[92vw\]/);
  for (const breakpoint of ["sm", "md", "lg", "xl", "2xl"]) {
    assert.match(
      drawer,
      new RegExp(
        `data-\\[vaul-drawer-direction=right\\]:${breakpoint}:w-\\[92vw\\]`,
      ),
    );
  }
  assert.match(drawer, /data-\[vaul-drawer-direction=right\]:max-w-\[96rem\]/);
  assert.match(drawer, /h-\[calc\(100dvh-0\.5rem\)\]/);
  assert.doesNotMatch(sharedDrawer, /92vw|96rem/);
  assert.match(panel, /PayloadAnalysisWorkbench/);
  assert.doesNotMatch(panel, /PayloadStageMatrix/);
  assert.doesNotMatch(panel, /captureAxis|readAxis|analysisAxis/);
  assert.match(matrix, /<Select[\s\S]*<SelectItem/);
  assert.match(matrix, /selectedStage/);
  assert.match(matrix, /analysisMode/);
  assert.match(workbench, /PayloadStageMatrix/);
  assert.match(workbench, /data-payload-mode-tabs/);
  assert.match(workbench, /data-payload-controls-scroll/);
  assert.match(workbench, /overflow-y-auto overscroll-y-contain/);
  assert.match(workbench, /data-payload-result-scroll/);
  assert.match(workbench, /<DropdownMenu[\s\S]*<DropdownMenuItem/);
  assert.match(workbench, /<Select[\s\S]*<SelectItem/);
  assert.doesNotMatch(workbench, /<button|<select/);
  assert.match(workbench, /aria-live="polite"/);
  assert.match(workbench, /grid w-full shrink-0 grid-cols-1 gap-2 sm:flex sm:w-auto/);
  assert.match(drawer, /value="payload" class="min-h-0 overflow-hidden/);
  assert.match(result, /lg:grid-cols-2/);
  assert.match(result, /break-all|break-words/);
  assert.match(result, /preview\(stage\.eofTail\.preview\)/);
  assert.match(result, /truncatedPreview\(stage\.eofTail\.preview\)/);
  assert.match(result, /copyPreview\(stage\.eofTail\.preview\)/);
  assert.match(page, /buildPayloadAnalysisQuery/);
  assert.match(page, /runPayloadAnalysis/);
  assert.match(page, /payloadAnalysis\.resultFor/);
  assert.match(
    page,
    /changePayloadContext[\s\S]*clearTransientStatus[\s\S]*clearErrors/,
  );
  for (const source of [page, drawer, panel, matrix, workbench, result]) {
    assert.doesNotMatch(source, /localStorage|sessionStorage|fetch\(|console\./);
  }
});
