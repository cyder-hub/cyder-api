import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  MAX_INLINE_ARTIFACT_BYTES,
  REQUEST_ARTIFACT_KINDS,
  artifactContentErrorPresentation,
  canDownloadArtifact,
  canPreviewArtifact,
  compareCompleteArtifactPair,
  decodeArtifactPreview,
  formatArtifactBytes,
  safeArtifactDownloadFilename,
  useRecordPayload,
  validateArtifactList,
} from "../src/pages/record/composables/useRecordPayload.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");
const textBuffer = (value) => new TextEncoder().encode(value).buffer;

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
  content_sha256: "a".repeat(64),
  object_sha256: "b".repeat(64),
  storage_backend: "LOCAL",
  object_state: "PRESENT",
  captured_at: 1_700_000_000_000,
  object_state_updated_at: 1_700_000_000_000,

  ...overrides,
});

const artifactList = (requestId, artifacts, overrides = {}) => ({
  record_format_version: 22,
  request_id: requestId,
  actual_response_mode: "NON_STREAMING",
  downstream_http_status: 200,
  artifacts,
  ...overrides,
});

const contentResponse = (body, contentDisposition) => ({
  body,
  status: 200,
  headers: {
    content_type: "application/json",
    content_encoding: "gzip",
    content_length: body.byteLength + 20,
    content_disposition: contentDisposition,
  },
});

const deferred = () => {
  let resolve;
  let reject;
  const promise = new Promise((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, resolve, reject };
};

test("V22 and V23 S3 metadata for a 429 response loads all four stages without fetching bodies", async () => {
  const requestId = "d753dcfb-e9f2-4be7-a9ab-592340c899a5";
  const sizes = [[134604, 36362], [134737, 36506], [162, 158], [435, 296]];
  for (const version of [22, 23]) {
    const metadata = artifactList(requestId, REQUEST_ARTIFACT_KINDS.map((kind, index) => artifact(kind, {
      storage_backend: "S3",
      original_size_bytes: sizes[index][0],
      stored_size_bytes: sizes[index][1],
      captured_at: 1793122733902,
      object_state_updated_at: 1793122734799,
    })), { record_format_version: version, downstream_http_status: 429 });
    let reads = 0, bodies = 0;
    const payload = useRecordPayload(key => key, {
      getRequestRecordArtifacts: async () => { reads++; return metadata; },
      getRequestRecordArtifactContent: async () => { bodies++; throw new Error("body must stay lazy"); },
    });
    await payload.loadMetadata(requestId);
    await payload.loadMetadata(requestId);
    assert.equal(payload.metadataError.value, null, `version ${version} metadata is valid`);
    assert.equal(payload.metadataLoaded.value, true);
    assert.deepEqual(payload.metadata.value, metadata);
    assert.equal(reads, 1);
    assert.equal(bodies, 0);
    for (const unknown of [21, 24]) assert.throws(() => validateArtifactList(requestId, { ...metadata, record_format_version: unknown }));
    assert.throws(() => validateArtifactList("another-request", metadata));
    assert.throws(() => validateArtifactList(requestId, { ...metadata, artifacts: [...metadata.artifacts, metadata.artifacts[0]] }));
    assert.throws(() => validateArtifactList(requestId, { ...metadata, artifacts: [artifact("DOWNSTREAM_REQUEST", { storage_backend: "UNKNOWN" })] }));
    payload.reset();
  }
});

test("payload metadata remains lazy, caches one request, and aborts on reset", async () => {
  const calls = [];
  let aborted = false;
  const payload = useRecordPayload((key) => key, {
    getRequestRecordArtifacts: (requestId, signal) => {
      calls.push(requestId);
      if (requestId === "request-a") {
        return Promise.resolve(
          artifactList(requestId, [artifact("DOWNSTREAM_REQUEST")]),
        );
      }
      return new Promise((resolve, reject) => {
        signal.addEventListener("abort", () => {
          aborted = true;
          const error = new Error("aborted");
          error.name = "AbortError";
          reject(error);
        });
      });
    },
    getRequestRecordArtifactContent: async () => {
      throw new Error("content must remain lazy");
    },
  });

  assert.deepEqual(calls, []);
  await payload.loadMetadata("request-a");
  await payload.loadMetadata("request-a");
  assert.deepEqual(calls, ["request-a"]);
  assert.equal(payload.metadataLoaded.value, true);
  assert.equal(payload.metadata.value.request_id, "request-a");

  const switching = payload.loadMetadata("request-b");
  assert.equal(payload.activeRequestId.value, "request-b");
  payload.reset();
  await switching;
  assert.equal(aborted, true);
  assert.equal(payload.activeRequestId.value, "");
  assert.equal(payload.metadata.value, null);
  assert.equal(payload.metadataError.value, null);
});

test("2 MiB boundary, JSON fallback, UTF-8, and opaque payload rules are exact", () => {
  const atLimit = artifact("DOWNSTREAM_REQUEST", {
    original_size_bytes: MAX_INLINE_ARTIFACT_BYTES,
  });
  assert.equal(canPreviewArtifact(atLimit), true);
  assert.equal(
    canPreviewArtifact(
      artifact("DOWNSTREAM_REQUEST", {
        original_size_bytes: MAX_INLINE_ARTIFACT_BYTES + 1,
      }),
    ),
    false,
  );
  assert.equal(
    canPreviewArtifact(
      artifact("DOWNSTREAM_REQUEST", { content_type: "BINARY" }),
    ),
    false,
  );
  assert.equal(
    canPreviewArtifact(
      artifact("DOWNSTREAM_REQUEST", { content_encoding: "GZIP" }),
    ),
    false,
  );
  assert.equal(canDownloadArtifact(atLimit), true);
  const s3Artifact = artifact("DOWNSTREAM_REQUEST", { storage_backend: "S3" });
  assert.equal(canPreviewArtifact(s3Artifact), true);
  assert.equal(canDownloadArtifact(s3Artifact), true);
  const partial = artifact("UPSTREAM_RESPONSE", {
    capture_outcome: "PARTIAL",
    partial_reason: "TIMEOUT",
  });
  assert.equal(canPreviewArtifact(partial), true);
  assert.equal(canDownloadArtifact(partial), true);
  assert.equal(
    canPreviewArtifact(
      artifact("UPSTREAM_RESPONSE", {
        capture_outcome: "PARTIAL",
        partial_reason: "TIMEOUT",
        original_size_bytes: MAX_INLINE_ARTIFACT_BYTES + 1,
      }),
    ),
    false,
  );
  assert.equal(
    canDownloadArtifact(
      artifact("UPSTREAM_RESPONSE", {
        capture_outcome: "PARTIAL",
        partial_reason: "TIMEOUT",
        original_size_bytes: MAX_INLINE_ARTIFACT_BYTES + 1,
      }),
    ),
    true,
  );
  assert.equal(
    canDownloadArtifact(
      artifact("DOWNSTREAM_REQUEST", { object_state: "CORRUPT" }),
    ),
    false,
  );

  assert.deepEqual(
    decodeArtifactPreview(atLimit, textBuffer('{"b":2,"a":1}')),
    {
      preview: '{\n  "b": 2,\n  "a": 1\n}',
      mode: "formatted-json",
      unavailable: null,
    },
  );
  assert.deepEqual(
    decodeArtifactPreview(atLimit, textBuffer("not-json")),
    { preview: "not-json", mode: "plain-text", unavailable: null },
  );
  assert.deepEqual(
    decodeArtifactPreview(atLimit, new Uint8Array([0xff]).buffer),
    { preview: null, mode: null, unavailable: "non-utf8" },
  );
  assert.equal(formatArtifactBytes(0), "0 B");
  assert.equal(formatArtifactBytes(1024), "1.00 KiB");
  assert.equal(formatArtifactBytes(2 * 1024 * 1024), "2.00 MiB");

  const requestId = "018f0f55-3333-7333-8333-333333333333";
  const expectedFilename = `cyder-${requestId}-downstream-request.json`;
  assert.equal(
    safeArtifactDownloadFilename(
      `attachment; filename="${expectedFilename}"`,
      requestId,
      "DOWNSTREAM_REQUEST",
      atLimit,
    ),
    expectedFilename,
  );
  assert.equal(
    safeArtifactDownloadFilename(
      'attachment; filename="cyder-018f0f55-4444-7444-8444-444444444444-upstream-request.bin"',
      requestId,
      "DOWNSTREAM_REQUEST",
      atLimit,
    ),
    expectedFilename,
  );
  const responseArtifact = artifact("DOWNSTREAM_RESPONSE");
  const responseFilename = `cyder-${requestId}-downstream-response.json`;
  assert.equal(
    safeArtifactDownloadFilename(
      `attachment; filename="${responseFilename}"`,
      requestId,
      "DOWNSTREAM_RESPONSE",
      responseArtifact,
    ),
    responseFilename,
  );
});

test("schema v4 metadata accepts Local/S3/null, rejects unknown backends, and validates all field matrices", () => {
  const requestId = "018f0f55-0000-7000-8000-000000000000";
  const four = REQUEST_ARTIFACT_KINDS.map((kind) => artifact(kind));
  assert.deepEqual(
    validateArtifactList(requestId, artifactList(requestId, four)).artifacts.map(
      (entry) => entry.artifact_kind,
    ),
    REQUEST_ARTIFACT_KINDS,
  );
  assert.equal(
    validateArtifactList(
      requestId,
      artifactList(requestId, [], {
        actual_response_mode: "STREAMING",
        downstream_http_status: 200,
      }),
    ).actual_response_mode,
    "STREAMING",
  );
  assert.equal(
    validateArtifactList(
      requestId,
      artifactList(requestId, [
        artifact("DOWNSTREAM_REQUEST", { storage_backend: "S3" }),
      ]),
    ).artifacts[0].storage_backend,
    "S3",
  );
  assert.throws(() =>
    validateArtifactList(
      requestId,
      artifactList(requestId, [
        artifact("DOWNSTREAM_REQUEST", { storage_backend: "UNKNOWN" }),
      ]),
    ),
  );
  assert.throws(() =>
    validateArtifactList(requestId, {
      ...artifactList(requestId, four),
      record_format_version: 21,
    }),
  );
  assert.throws(() =>
    validateArtifactList(
      requestId,
      artifactList(requestId, [], {
        actual_response_mode: "NOT_FORMED",
        downstream_http_status: 200,
      }),
    ),
  );
  for (const partialReason of [
    "EXECUTION_INTERRUPTED",
    "CLIENT_CANCELLED",
    "TIMEOUT",
    "BODY_LIMIT_EXCEEDED",
    "CAPTURE_CAPACITY_EXHAUSTED",
    "CAPTURE_STORAGE_INTERRUPTED",
    "SHUTDOWN_INTERRUPTED",
  ]) {
    assert.equal(
      validateArtifactList(
        requestId,
        artifactList(requestId, [
          artifact("UPSTREAM_RESPONSE", {
            capture_outcome: "PARTIAL",
            partial_reason: partialReason,
          }),
        ]),
      ).artifacts[0].partial_reason,
      partialReason,
    );
  }
  for (const invalid of [
    artifact("UPSTREAM_RESPONSE", {
      capture_outcome: "PARTIAL",
      partial_reason: "UNKNOWN_REASON",
    }),
    artifact("UPSTREAM_RESPONSE", {
      capture_outcome: "PARTIAL",
      partial_reason: null,
    }),
    artifact("UPSTREAM_RESPONSE", {
      capture_outcome: "COMPLETE",
      partial_reason: "TIMEOUT",
    }),
    artifact("UPSTREAM_RESPONSE", {
      capture_outcome: "PARTIAL",
      partial_reason: "TIMEOUT",
      failure_code: "WRITER_UNAVAILABLE",
    }),
    artifact("UPSTREAM_RESPONSE", { capture_outcome: "UNKNOWN" }),
  ]) {
    assert.throws(() =>
      validateArtifactList(requestId, artifactList(requestId, [invalid])),
    );
  }
  const failed = artifact("DOWNSTREAM_RESPONSE", {
    capture_outcome: "FAILED",
    partial_reason: null,
    failure_code: "WRITER_UNAVAILABLE",
    storage_format: null,
    stored_size_bytes: null,
    content_sha256: null,
    object_sha256: null,
    storage_backend: null,
    object_state: "NOT_CREATED",

  });
  assert.equal(
    validateArtifactList(requestId, artifactList(requestId, [failed])).artifacts[0]
      .capture_outcome,
    "FAILED",
  );
  assert.throws(() =>
    validateArtifactList(
      requestId,
      artifactList(requestId, [four[1], four[0]]),
    ),
  );
  assert.throws(() =>
    validateArtifactList(
      requestId,
      artifactList(requestId, [four[0], four[0]]),
    ),
  );
});

test("pair comparison uses only hashes from two complete captures", () => {
  const left = artifact("DOWNSTREAM_REQUEST", { content_sha256: "1".repeat(64) });
  assert.equal(
    compareCompleteArtifactPair(
      left,
      artifact("UPSTREAM_REQUEST", { content_sha256: "1".repeat(64) }),
    ),
    "equal",
  );
  assert.equal(
    compareCompleteArtifactPair(
      left,
      artifact("UPSTREAM_REQUEST", { content_sha256: "2".repeat(64) }),
    ),
    "different",
  );
  assert.equal(
    compareCompleteArtifactPair(
      left,
      artifact("UPSTREAM_REQUEST", {
        capture_outcome: "FAILED",
        content_sha256: null,
      }),
    ),
    null,
  );
  assert.equal(
    compareCompleteArtifactPair(
      left,
      artifact("UPSTREAM_REQUEST", {
        capture_outcome: "PARTIAL",
        partial_reason: "TIMEOUT",
      }),
    ),
    null,
  );
  assert.equal(compareCompleteArtifactPair(left, null), null);
});

test("artifact numeric errors have exhaustive typed operator presentations", () => {
  const expected = new Map([
    [1303, ["stage-not-formed", "recordPage.payload.errors.stageNotFormed"]],
    [1304, ["capture-failed", "recordPage.payload.errors.captureFailed"]],
    [1305, ["missing", "recordPage.payload.errors.missing"]],
    [1306, ["corrupt", "recordPage.payload.errors.corrupt"]],
    [1309, ["storage-unavailable", "recordPage.payload.errors.storageUnavailable"]],
    [1311, ["evidence-inconsistent", "recordPage.payload.errors.evidenceInconsistent"]],
    [1312, ["audit-unavailable", "recordPage.payload.errors.auditUnavailable"]],
  ]);
  for (const [code, [kind, key]] of expected) {
    assert.deepEqual(
      artifactContentErrorPresentation(
        { response: { data: { code } } },
        (value) => value,
      ),
      { kind, message: key },
    );
  }
  assert.deepEqual(
    artifactContentErrorPresentation(new Error("network"), (value) => value),
    { kind: "content", message: "recordPage.payload.errors.content" },
  );
});

test("partial response prefixes preview and download as browser-decoded application bytes", async () => {
  const requestId = "018f0f55-6666-7666-8666-666666666666";
  const body = textBuffer("data: retained-prefix\n\n");
  const downloads = [];
  const payload = useRecordPayload(
    (key) => key,
    {
      getRequestRecordArtifacts: async () =>
        artifactList(
          requestId,
          [
            artifact("DOWNSTREAM_RESPONSE", {
              capture_outcome: "PARTIAL",
              partial_reason: "CLIENT_CANCELLED",
              content_type: "TEXT",
              original_size_bytes: body.byteLength,
            }),
          ],
          {
            actual_response_mode: "STREAMING",
            downstream_http_status: 200,
          },
        ),
      getRequestRecordArtifactContent: async () =>
        contentResponse(
          body,
          `attachment; filename="cyder-${requestId}-downstream-response.txt"`,
        ),
    },
    (download) => downloads.push(download),
  );

  await payload.loadMetadata(requestId);
  await payload.previewArtifact("DOWNSTREAM_RESPONSE");
  assert.equal(payload.downstreamResponse.preview, "data: retained-prefix\n\n");
  assert.equal(payload.downstreamResponse.previewMode, "plain-text");
  await payload.downloadArtifact("DOWNSTREAM_RESPONSE");
  assert.equal(downloads.length, 1);
  assert.equal(downloads[0].body, body);
  assert.equal(
    downloads[0].filename,
    `cyder-${requestId}-downstream-response.txt`,
  );
});

test("all four payload stages keep independent concurrent state and explicit downloads", async () => {
  const requestId = "018f0f55-1111-7111-8111-111111111111";
  const pendingByPath = new Map([
    ["downstream-request", deferred()],
    ["upstream-request", deferred()],
    ["upstream-response", deferred()],
    ["downstream-response", deferred()],
  ]);
  let downstreamCalls = 0;
  const downloads = [];
  const payload = useRecordPayload(
    (key) => key,
    {
      getRequestRecordArtifacts: async () =>
        artifactList(requestId, [
          artifact("DOWNSTREAM_REQUEST"),
          artifact("UPSTREAM_REQUEST"),
          artifact("UPSTREAM_RESPONSE"),
          artifact("DOWNSTREAM_RESPONSE"),
        ]),
      getRequestRecordArtifactContent: async (_requestId, kind) => {
        if (kind !== "downstream-request" || downstreamCalls === 0) {
          if (kind === "downstream-request") downstreamCalls += 1;
          return pendingByPath.get(kind).promise;
        }
        downstreamCalls += 1;
        const body = textBuffer('{"download":true}');
        return contentResponse(
          body,
          `attachment; filename="cyder-${requestId}-downstream-request.json"`,
        );
      },
    },
    (download) => downloads.push(download),
  );
  await payload.loadMetadata(requestId);

  const previews = REQUEST_ARTIFACT_KINDS.map((kind) =>
    payload.previewArtifact(kind),
  );
  for (const kind of REQUEST_ARTIFACT_KINDS) {
    assert.equal(payload.contentStates[kind].loadingAction, "preview");
  }

  pendingByPath.get("upstream-response").resolve(
    contentResponse(
      textBuffer('{"stage":"upstream-response"}'),
      `attachment; filename="cyder-${requestId}-upstream-response.json"`,
    ),
  );
  await previews[2];
  assert.equal(payload.upstreamResponse.loadingAction, null);
  assert.equal(payload.upstreamResponse.previewMode, "formatted-json");
  for (const kind of [
    "DOWNSTREAM_REQUEST",
    "UPSTREAM_REQUEST",
    "DOWNSTREAM_RESPONSE",
  ]) {
    assert.equal(payload.contentStates[kind].loadingAction, "preview");
  }

  for (const [index, kind] of REQUEST_ARTIFACT_KINDS.entries()) {
    if (kind === "UPSTREAM_RESPONSE") continue;
    const path = {
      DOWNSTREAM_REQUEST: "downstream-request",
      UPSTREAM_REQUEST: "upstream-request",
      DOWNSTREAM_RESPONSE: "downstream-response",
    }[kind];
    pendingByPath.get(path).resolve(
      contentResponse(
        textBuffer(`{"stage":"${path}"}`),
        `attachment; filename="cyder-${requestId}-${path}.json"`,
      ),
    );
    await previews[index];
  }
  assert.equal(payload.downstreamRequest.previewMode, "formatted-json");
  assert.equal(payload.upstreamRequest.previewMode, "formatted-json");
  assert.equal(payload.downstreamResponse.previewMode, "formatted-json");

  await payload.downloadArtifact("DOWNSTREAM_REQUEST");
  assert.equal(downloads.length, 1);
  assert.equal(
    downloads[0].filename,
    `cyder-${requestId}-downstream-request.json`,
  );
  assert.equal(downloads[0].body.byteLength, 17);
  for (const kind of REQUEST_ARTIFACT_KINDS) {
    assert.equal("body" in payload.contentStates[kind], false);
  }
});

test("reset aborts an active content read without leaving an error or stale preview", async () => {
  const requestId = "018f0f55-2222-7222-8222-222222222222";
  let contentAborted = false;
  const payload = useRecordPayload((key) => key, {
    getRequestRecordArtifacts: async () =>
      artifactList(requestId, [artifact("DOWNSTREAM_REQUEST")]),
    getRequestRecordArtifactContent: (_requestId, _kind, signal) =>
      new Promise((resolve, reject) => {
        signal.addEventListener("abort", () => {
          contentAborted = true;
          const error = new Error("cancelled");
          error.name = "CanceledError";
          reject(error);
        });
      }),
  });
  await payload.loadMetadata(requestId);
  const pending = payload.previewArtifact("DOWNSTREAM_REQUEST");
  assert.equal(payload.downstreamRequest.loadingAction, "preview");
  payload.reset();
  await pending;
  assert.equal(contentAborted, true);
  assert.equal(payload.downstreamRequest.loadingAction, null);
  assert.equal(payload.downstreamRequest.error, null);
  assert.equal(payload.downstreamRequest.preview, null);
});

test("one stage can abort while another stage completes, then retry remains stage-local", async () => {
  const requestId = "018f0f55-2222-7222-8222-222222222223";
  const pendingByKind = new Map();
  const aborted = [];
  const payload = useRecordPayload((key) => key, {
    getRequestRecordArtifacts: async () =>
      artifactList(requestId, [
        artifact("DOWNSTREAM_REQUEST"),
        artifact("DOWNSTREAM_RESPONSE"),
      ]),
    getRequestRecordArtifactContent: (_requestId, kind, signal) =>
      new Promise((resolve, reject) => {
        pendingByKind.set(kind, resolve);
        signal.addEventListener("abort", () => {
          aborted.push(kind);
          const error = new Error("cancelled");
          error.name = "AbortError";
          reject(error);
        });
      }),
  });
  await payload.loadMetadata(requestId);
  const requestPreview = payload.previewArtifact("DOWNSTREAM_REQUEST");
  const responsePreview = payload.previewArtifact("DOWNSTREAM_RESPONSE");
  payload.cancelContent("DOWNSTREAM_REQUEST");
  await requestPreview;
  assert.deepEqual(aborted, ["downstream-request"]);
  assert.equal(payload.downstreamRequest.loadingAction, null);
  assert.equal(payload.downstreamRequest.error, null);
  assert.equal(payload.downstreamResponse.loadingAction, "preview");

  pendingByKind.get("downstream-response")(
    contentResponse(
      textBuffer('{"response":true}'),
      `attachment; filename="cyder-${requestId}-downstream-response.json"`,
    ),
  );
  await responsePreview;
  assert.equal(payload.downstreamResponse.previewMode, "formatted-json");
});

test("typed content failure refreshes metadata and retries only the failed stage", async () => {
  const requestId = "018f0f55-2222-7222-8222-222222222224";
  let metadataCalls = 0;
  let contentCalls = 0;
  const payload = useRecordPayload((key) => key, {
    getRequestRecordArtifacts: async () => {
      metadataCalls += 1;
      return artifactList(requestId, [artifact("UPSTREAM_RESPONSE")]);
    },
    getRequestRecordArtifactContent: async () => {
      contentCalls += 1;
      if (contentCalls === 1) {
        throw { response: { data: { code: 1311 } } };
      }
      return contentResponse(
        textBuffer('{"retried":true}'),
        `attachment; filename="cyder-${requestId}-upstream-response.json"`,
      );
    },
  });
  await payload.loadMetadata(requestId);
  await payload.previewArtifact("UPSTREAM_RESPONSE");
  assert.equal(metadataCalls, 2);
  assert.equal(payload.upstreamResponse.errorKind, "evidence-inconsistent");
  assert.equal(
    payload.upstreamResponse.error,
    "recordPage.payload.errors.evidenceInconsistent",
  );

  await payload.retryContent("UPSTREAM_RESPONSE");
  assert.equal(contentCalls, 2);
  assert.equal(payload.upstreamResponse.errorKind, null);
  assert.equal(payload.upstreamResponse.previewMode, "formatted-json");
  assert.equal(payload.downstreamRequest.lastAction, null);
});

test("record switch aborts all stages and discards a stale completion", async () => {
  const stale = deferred();
  let staleSignal;
  const payload = useRecordPayload((key) => key, {
    getRequestRecordArtifacts: async (requestId) =>
      artifactList(requestId, [artifact("DOWNSTREAM_REQUEST")]),
    getRequestRecordArtifactContent: async (_requestId, _kind, signal) => {
      staleSignal = signal;
      return stale.promise;
    },
  });
  await payload.loadMetadata("request-a");
  const stalePreview = payload.previewArtifact("DOWNSTREAM_REQUEST");
  await payload.loadMetadata("request-b");
  assert.equal(staleSignal.aborted, true);
  stale.resolve(
    contentResponse(
      textBuffer('{"stale":true}'),
      'attachment; filename="cyder-request-a-downstream-request.json"',
    ),
  );
  await stalePreview;
  assert.equal(payload.activeRequestId.value, "request-b");
  assert.equal(payload.downstreamRequest.preview, null);
  assert.equal(payload.downstreamRequest.error, null);
});

test("any non-abort content stream failure refreshes lifecycle metadata", async () => {
  const requestId = "018f0f55-5555-7555-8555-555555555555";
  let metadataCalls = 0;
  const payload = useRecordPayload((key) => key, {
    getRequestRecordArtifacts: async () => {
      metadataCalls += 1;
      return artifactList(requestId, [
        artifact("DOWNSTREAM_REQUEST", {
          object_state: metadataCalls === 1 ? "PRESENT" : "CORRUPT",
        }),
      ]);
    },
    getRequestRecordArtifactContent: async () => {
      throw new Error("truncated response stream");
    },
  });

  await payload.loadMetadata(requestId);
  await payload.previewArtifact("DOWNSTREAM_REQUEST");

  assert.equal(metadataCalls, 2);
  assert.equal(payload.artifactFor("DOWNSTREAM_REQUEST").object_state, "CORRUPT");
  assert.equal(payload.downstreamRequest.loadingAction, null);
});

test("Payload UI uses the shared raw auth path, route-lazy loading, and no persistent body owner", async () => {
  const [http, refresh, records, page, panel, workbench, composable, store] =
    await Promise.all([
      readSource("src/services/http.ts"),
      readSource("src/services/httpAuthRefresh.ts"),
      readSource("src/services/records.ts"),
      readSource("src/pages/record/RecordPage.vue"),
      readSource("src/pages/record/components/RecordPayloadPanel.vue"),
      readSource("src/pages/record/components/payload/PayloadAnalysisWorkbench.vue"),
      readSource("src/pages/record/composables/useRecordPayload.ts"),
      readSource("src/store/requestRecordStore.ts"),
    ]);

  assert.match(http, /getRawManagerResponse/);
  assert.match(http, /_cyderPreserveRawResponse/);
  assert.match(refresh, /MAX_BINARY_MANAGER_ERROR_BYTES = 64 \* 1024/);
  assert.match(refresh, /TextDecoder\("utf-8", \{ fatal: true \}\)/);
  assert.match(refresh, /data instanceof Blob/);
  assert.match(refresh, /data instanceof ArrayBuffer/);
  assert.match(records, /responseType: "arraybuffer"/);
  assert.match(records, /content-disposition/);
  assert.match(records, /signal/);
  assert.match(
    page,
    /tab === "payload" && requestId && operation[\s\S]*payload\.loadMetadata/,
  );
  assert.match(page, /payload\.reset\(\)/g);
  assert.match(
    page,
    /onBeforeUnmount\(\(\) => \{[\s\S]*payload\.reset\(\);[\s\S]*payloadAnalysis\.dispose\(\);[\s\S]*\}\);/,
  );
  assert.doesNotMatch(panel, /PayloadStageMatrix/);
  assert.match(workbench, /PayloadStageMatrix/);
  assert.match(panel, /PayloadAnalysisWorkbench/);
  assert.match(page, /:payload-analysis-active="payloadAnalysis\.active\.value"/);
  assert.match(page, /@cancel-payload-analysis="payloadAnalysis\.cancel\('user'\)"/);
  assert.doesNotMatch(page, /:payload-content-states="payload\.contentStates"/);
  assert.match(panel, /detailLoading && record === null/);
  assert.match(panel, /detailError && record === null/);
  assert.match(panel, /\$emit\('retry-detail'\)/);
  assert.doesNotMatch(panel, /<a\b/i);

  for (const source of [page, panel, composable, store]) {
    assert.doesNotMatch(source, /localStorage|sessionStorage|console\./);
  }
  assert.doesNotMatch(store, /payload|artifact|sha256/i);
  assert.doesNotMatch(composable, /useRequestRecordStore|defineStore|pinia/);
  assert.doesNotMatch(composable, /DecompressionStream|pako|content_length/);
  assert.doesNotMatch(composable, /createAnalysisWorker|createRequestPayloadAnalysisWorker/);
});
