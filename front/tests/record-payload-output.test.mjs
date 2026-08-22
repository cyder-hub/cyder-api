import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  COPY_TEXT_MAX_UTF8_BYTES,
  canCopyText,
  copyText,
} from "../src/utils/clipboard.ts";
import {
  buildPayloadAnalysisExport,
  markedPreviewText,
  payloadArtifactDownloadFilename,
  payloadExportBlob,
  payloadExportFilename,
  saveBrowserBlob,
} from "../src/pages/record/payload-analysis/output.ts";
import { useRecordPayloadOutput } from "../src/pages/record/composables/useRecordPayloadOutput.ts";

const REQUEST_ID = "018f0f55-5555-7555-8555-555555555555";
const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");
const artifact = (kind = "DOWNSTREAM_REQUEST", overrides = {}) => ({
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
  content_sha256: "a".repeat(64),
  object_sha256: "b".repeat(64),
  storage_backend: "LOCAL",
  object_state: "PRESENT",
  captured_at: 10,
  object_state_updated_at: 11,
  last_verified_at: 12,
  ...overrides,
});
const metadata = (artifacts) => ({
  artifact_schema_version: 4,
  request_id: REQUEST_ID,
  actual_response_mode: "NON_STREAMING",
  downstream_http_status: 200,
  artifacts,
});
const identity = (entry) => ({
  artifactKind: entry.artifact_kind,
  capturedAt: entry.captured_at,
  objectStateUpdatedAt: entry.object_state_updated_at,
  originalSizeBytes: entry.original_size_bytes,
  storedSizeBytes: entry.stored_size_bytes,
  contentSha256: entry.content_sha256,
  objectSha256: entry.object_sha256,
  storageBackend: entry.storage_backend,
});
const resultMessage = (mode, result, completion = "complete") => ({
  protocolVersion: 1,
  type: "result",
  actionId: "action-1",
  generation: 1,
  mode,
  completion,
  stopReason: completion === "truncated" ? "match-cap" : null,
  result,
  resources: { retainedInputBytes: 0, retainedNodes: 0, retainedResults: 1 },
});
const slot = (mode, parameters, result, artifacts, completion) => ({
  requestId: REQUEST_ID,
  mode,
  stage: mode === "events" ? "upstream_response" : "downstream_request",
  parameters,
  result: resultMessage(mode, result, completion),
  artifactIdentities: artifacts.map(identity),
});

test("2 MiB copy gate runs before Clipboard, copy-event, and textarea paths", async () => {
  const atLimit = "x".repeat(COPY_TEXT_MAX_UTF8_BYTES);
  const overLimit = `${atLimit}x`;
  assert.equal(canCopyText(atLimit), true);
  assert.equal(canCopyText(overLimit), false);
  assert.equal(canCopyText("😀".repeat(COPY_TEXT_MAX_UTF8_BYTES / 4)), true);
  assert.equal(canCopyText(`${"😀".repeat(COPY_TEXT_MAX_UTF8_BYTES / 4)}a`), false);

  for (const path of ["clipboard", "copy-event", "textarea"]) {
    const calls = [];
    const dependencies = {
      writeText:
        path === "clipboard"
          ? async (text) => calls.push(["clipboard", text.length])
          : async () => {
              throw new Error("clipboard unavailable");
            },
      copyWithCopyEvent: (text) => {
        calls.push(["copy-event", text.length]);
        return path === "copy-event";
      },
      copyWithTextarea: (text) => {
        calls.push(["textarea", text.length]);
        return path === "textarea";
      },
    };
    assert.equal(await copyText(atLimit, dependencies), true);
    calls.length = 0;
    assert.equal(await copyText(overLimit, dependencies), false);
    assert.deepEqual(calls, []);
  }
  assert.equal(await copyText("", {
    copyWithCopyEvent: () => true,
    copyWithTextarea: () => true,
  }), false);
});

test("bounded preview copy is explicitly marked with original counts", () => {
  assert.equal(
    markedPreviewText({
      text: "secret…",
      truncated: true,
      originalUtf8Bytes: 800,
      originalCodePoints: 700,
    }),
    "secret…\n[PREVIEW ONLY — truncated from 800 UTF-8 bytes / 700 code points]",
  );
  assert.equal(
    markedPreviewText({ text: "complete", truncated: false }),
    "complete",
  );
});

test("Blob saving uses fixed filenames and always removes anchor and revokes URL", () => {
  const entry = artifact("DOWNSTREAM_RESPONSE", {
    capture_outcome: "PARTIAL",
    partial_reason: "TIMEOUT",
    content_type: "TEXT",
  });
  assert.equal(
    payloadArtifactDownloadFilename(
      REQUEST_ID,
      entry,
      `attachment; filename="cyder-${REQUEST_ID}-downstream-response.txt"`,
    ),
    `cyder-${REQUEST_ID}-downstream-response.txt`,
  );
  assert.equal(
    payloadArtifactDownloadFilename(REQUEST_ID, entry, 'attachment; filename="../../secret"'),
    `cyder-${REQUEST_ID}-downstream-response.txt`,
  );
  assert.equal(
    payloadExportFilename(REQUEST_ID, "text-search"),
    `cyder-${REQUEST_ID}-text-search.json`,
  );
  assert.throws(() => payloadExportFilename("../../secret", "json-diff"));

  for (const clickFails of [false, true]) {
    const calls = [];
    const anchor = {
      href: "",
      download: "",
      rel: "",
      click: () => {
        calls.push("click");
        if (clickFails) throw new Error("browser save failed");
      },
      remove: () => calls.push("remove"),
    };
    const operation = () =>
      saveBrowserBlob(
        { blob: new Blob(["body"]), filename: "safe.json" },
        {
          createObjectURL: () => {
            calls.push("create");
            return "blob:safe";
          },
          revokeObjectURL: (url) => calls.push(`revoke:${url}`),
          createAnchor: () => anchor,
          appendAnchor: () => calls.push("append"),
        },
      );
    if (clickFails) assert.throws(operation, /browser save failed/);
    else operation();
    assert.deepEqual(calls, ["create", "append", "click", "remove", "revoke:blob:safe"]);
  }
});

test("schema v1 exports exact diff, search, and SSE parameters without raw bodies", async () => {
  const left = artifact("DOWNSTREAM_REQUEST");
  const right = artifact("UPSTREAM_REQUEST");
  const fixtures = [
    slot(
      "compare",
      {
        mode: "compare",
        pair: "request",
        leftStreamId: "DOWNSTREAM_REQUEST",
        rightStreamId: "UPSTREAM_REQUEST",
        leftWireFamily: "OPENAI",
        rightWireFamily: "OPENAI",
        sameWire: true,
        streamingResponse: false,
      },
      {
        kind: "json-diff",
        analysisComplete: true,
        truncated: false,
        sides: {
          left: { artifactKind: left.artifact_kind, sourceBytes: 18, readVerified: true },
          right: { artifactKind: right.artifact_kind, sourceBytes: 18, readVerified: true },
        },
        differences: [],
        limits: { differences: 2000 },
      },
      [left, right],
    ),
    slot(
      "search",
      { mode: "search", scope: "all", literal: " secret ", caseMode: "exact" },
      {
        kind: "text-search",
        analysisComplete: false,
        truncated: true,
        stages: [{ artifactKind: left.artifact_kind, scanRange: { start: 0, end: 18 }, readVerified: false, hits: [] }],
      },
      [left],
      "truncated",
    ),
    slot(
      "events",
      { mode: "events", direction: "both", dispatch: "dispatched", event: "message", id: "7", data: "delta" },
      {
        kind: "sse-events",
        analysisComplete: true,
        truncated: false,
        stages: [{ artifactKind: "UPSTREAM_RESPONSE", scanRange: { start: 0, end: 18 }, readVerified: true, matches: [] }],
      },
      [artifact("UPSTREAM_RESPONSE", { content_type: "TEXT" })],
    ),
  ];
  for (const fixture of fixtures) {
    const value = buildPayloadAnalysisExport({
      slot: fixture,
      metadata: metadata(
        fixture.artifactIdentities.map((entry) =>
          [left, right, artifact("UPSTREAM_RESPONSE", { content_type: "TEXT" })].find(
            (candidate) => candidate.artifact_kind === entry.artifactKind,
          ),
        ),
      ),
      generatedAt: "2026-08-22T00:00:00.000Z",
    });
    assert.deepEqual(Object.keys(value), [
      "schema_version",
      "client_derived",
      "result_kind",
      "generated_at",
      "request_id",
      "artifacts",
      "action_parameters",
      "scan_ranges",
      "read_verification",
      "analysis_complete",
      "truncated",
      "stop_reason",
      "result",
    ]);
    assert.equal(value.schema_version, 1);
    assert.equal(value.client_derived, true);
    assert.equal("raw_body" in value, false);
    const blob = payloadExportBlob(value);
    assert.equal(blob.type, "application/json;charset=utf-8");
    assert.deepEqual(JSON.parse(await blob.text()), value);
  }
});

test("output controller covers success, Abort, auth/preflight, post-header refresh, and browser save failure", async () => {
  const entry = artifact();
  let mode = "success";
  let refreshes = 0;
  const saved = [];
  let release;
  const output = useRecordPayloadOutput({
    downloadArtifact: async ({ signal }) => {
      if (mode === "pending") {
        return new Promise((resolve, reject) => {
          release = resolve;
          signal.addEventListener("abort", () => reject({ kind: "cancelled" }), { once: true });
        });
      }
      if (mode === "preflight") throw { kind: "preflight", code: 1435 };
      if (mode === "post-header") {
        throw { kind: "post-header", metadataRefreshRequired: true };
      }
      return { blob: new Blob(["exact bytes"]), headers: { contentType: "application/json" } };
    },
    saveBlob: (download) => {
      if (mode === "save-failure") throw new Error("save failed");
      saved.push(download);
    },
    refreshMetadata: async () => {
      refreshes += 1;
    },
    now: () => new Date("2026-08-22T00:00:00.000Z"),
  });
  assert.equal(await output.download(REQUEST_ID, entry), true);
  assert.equal(await saved[0].blob.text(), "exact bytes");

  mode = "pending";
  const pending = output.download(REQUEST_ID, entry);
  output.cancelDownload();
  assert.equal(await pending, false);
  void release;
  assert.equal(output.downloadError.value, null);

  mode = "preflight";
  assert.equal(await output.download(REQUEST_ID, entry), false);
  assert.equal(output.downloadError.value, "preflight · 1435");
  mode = "post-header";
  assert.equal(await output.download(REQUEST_ID, entry), false);
  assert.equal(output.downloadError.value, "post-header");
  assert.equal(refreshes, 1);
  mode = "save-failure";
  assert.equal(await output.download(REQUEST_ID, entry), false);
  assert.equal(output.downloadError.value, "browser-save");
  assert.equal(
    output.exportResult(
      slot(
        "inspect",
        { mode: "inspect", stage: "DOWNSTREAM_REQUEST" },
        { kind: "json-inspect" },
        [entry],
      ),
      metadata([entry]),
    ),
    false,
  );
  assert.equal(output.exportError.value, "result-not-exportable");
  output.clearErrors();
  assert.equal(output.downloadError.value, null);
  assert.equal(output.exportError.value, null);
});

test("Payload output UI confirms sensitive exports and contains no persistence or upload path", async () => {
  const sources = await Promise.all([
    readSource("src/pages/record/components/payload/PayloadAnalysisResult.vue"),
    readSource("src/pages/record/components/payload/PayloadAnalysisWorkbench.vue"),
    readSource("src/pages/record/composables/useRecordPayloadOutput.ts"),
    readSource("src/pages/record/payload-analysis/output.ts"),
  ]);
  assert.match(sources[0], /AlertDialog[\s\S]*exportWarning[\s\S]*action_parameters|parametersSummary/);
  assert.match(sources[0], /copyPreview/);
  assert.match(sources[1], /download-artifact|\$emit\('download'\)/);
  assert.match(sources[3], /application\/json;charset=utf-8/);
  for (const source of sources) {
    assert.doesNotMatch(source, /localStorage|sessionStorage|indexedDB|caches\.|showSaveFilePicker|presigned|\.zip|\.har|fetch\(|console\./i);
  }
});
