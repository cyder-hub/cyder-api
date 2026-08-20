import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  MAX_INLINE_ARTIFACT_BYTES,
  canDownloadArtifact,
  canPreviewArtifact,
  decodeArtifactPreview,
  formatArtifactBytes,
  safeArtifactDownloadFilename,
  useRecordPayload,
} from "../src/pages/record/composables/useRecordPayload.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");
const textBuffer = (value) => new TextEncoder().encode(value).buffer;

const artifact = (kind, overrides = {}) => ({
  artifact_kind: kind,
  capture_outcome: "COMPLETE",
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
  last_verified_at: null,
  ...overrides,
});

const artifactList = (requestId, artifacts) => ({
  artifact_schema_version: 1,
  request_id: requestId,
  artifacts,
});

const contentResponse = (body, contentDisposition) => ({
  body,
  status: 200,
  headers: {
    content_type: "application/json",
    content_encoding: null,
    content_length: body.byteLength,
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
});

test("downstream and upstream content requests keep independent state and explicit downloads", async () => {
  const requestId = "018f0f55-1111-7111-8111-111111111111";
  const downstreamPending = deferred();
  const upstreamPending = deferred();
  let downstreamCalls = 0;
  const downloads = [];
  const payload = useRecordPayload(
    (key) => key,
    {
      getRequestRecordArtifacts: async () =>
        artifactList(requestId, [
          artifact("DOWNSTREAM_REQUEST"),
          artifact("UPSTREAM_REQUEST"),
        ]),
      getRequestRecordArtifactContent: async (_requestId, kind) => {
        if (kind === "upstream-request") return upstreamPending.promise;
        downstreamCalls += 1;
        if (downstreamCalls === 1) return downstreamPending.promise;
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

  const downstreamPreview = payload.previewArtifact("DOWNSTREAM_REQUEST");
  const upstreamPreview = payload.previewArtifact("UPSTREAM_REQUEST");
  assert.equal(payload.downstream.loadingAction, "preview");
  assert.equal(payload.upstream.loadingAction, "preview");

  upstreamPending.resolve(
    contentResponse(
      textBuffer('{"upstream":true}'),
      `attachment; filename="cyder-${requestId}-upstream-request.json"`,
    ),
  );
  await upstreamPreview;
  assert.equal(payload.upstream.loadingAction, null);
  assert.equal(payload.upstream.previewMode, "formatted-json");
  assert.equal(payload.downstream.loadingAction, "preview");

  downstreamPending.resolve(
    contentResponse(
      textBuffer("invalid-json-but-text"),
      `attachment; filename="cyder-${requestId}-downstream-request.json"`,
    ),
  );
  await downstreamPreview;
  assert.equal(payload.downstream.previewMode, "plain-text");
  assert.equal(payload.downstream.preview, "invalid-json-but-text");

  await payload.downloadArtifact("DOWNSTREAM_REQUEST");
  assert.equal(downloads.length, 1);
  assert.equal(
    downloads[0].filename,
    `cyder-${requestId}-downstream-request.json`,
  );
  assert.equal(downloads[0].body.byteLength, 17);
  assert.equal("body" in payload.downstream, false);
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
  assert.equal(payload.downstream.loadingAction, "preview");
  payload.reset();
  await pending;
  assert.equal(contentAborted, true);
  assert.equal(payload.downstream.loadingAction, null);
  assert.equal(payload.downstream.error, null);
  assert.equal(payload.downstream.preview, null);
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
  assert.equal(payload.downstream.loadingAction, null);
});

test("Payload UI uses the shared raw auth path, route-lazy loading, and no persistent body owner", async () => {
  const [http, refresh, records, page, panel, composable, store] =
    await Promise.all([
      readSource("src/services/http.ts"),
      readSource("src/services/httpAuthRefresh.ts"),
      readSource("src/services/records.ts"),
      readSource("src/pages/record/RecordPage.vue"),
      readSource("src/pages/record/components/RecordPayloadPanel.vue"),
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
    /tab !== "payload" \|\| !requestId \|\| !operation[\s\S]*operation === "MODELS_LIST"[\s\S]*payload\.loadMetadata/,
  );
  assert.match(page, /payload\.reset\(\)/g);
  assert.match(page, /onBeforeUnmount\(payload\.reset\)/);
  assert.match(panel, /lg:grid-cols-2/);
  assert.match(panel, /detailLoading && operation === null/);
  assert.match(panel, /detailError && operation === null/);
  assert.match(panel, /\$emit\('retry-detail'\)/);
  assert.match(panel, /UI formatted JSON|formattedJson/);
  assert.doesNotMatch(panel, /<a\b/i);

  for (const source of [page, panel, composable, store]) {
    assert.doesNotMatch(source, /localStorage|sessionStorage|console\./);
  }
  assert.doesNotMatch(store, /payload|artifact|sha256/i);
  assert.doesNotMatch(composable, /useRequestRecordStore|defineStore|pinia/);
});
