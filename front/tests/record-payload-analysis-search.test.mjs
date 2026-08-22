import test from "node:test";
import assert from "node:assert/strict";

import { PAYLOAD_ANALYSIS_PROTOCOL_VERSION } from "../src/pages/record/payload-analysis/contracts.ts";
import { createPayloadAnalysisWorkerProtocolRuntime } from "../src/pages/record/payload-analysis/workerProtocolRuntime.ts";
import { createSearchWorkerAnalyzer } from "../src/pages/record/payload-analysis/search/adapter.ts";
import {
  PAYLOAD_STAGE_ORDER,
  buildSearchStagePlan,
  evaluateSearchStage,
} from "../src/pages/record/payload-analysis/search/eligibility.ts";
import {
  SEARCH_MAX_HITS,
  SEARCH_QUERY_MAX_UTF8_BYTES,
  SEARCH_SNIPPET_MAX_CODE_POINTS,
  IncrementalLiteralScanner,
  validateSearchQuery,
} from "../src/pages/record/payload-analysis/search/literalScanner.ts";

const encoder = new TextEncoder();

function exactBuffer(bytes) {
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
}

function encoded(value) {
  return exactBuffer(encoder.encode(value));
}

function scan(body, query, caseMode = "exact", chunkBytes = null) {
  const scanner = new IncrementalLiteralScanner(query, caseMode);
  const bytes = encoder.encode(body);
  if (chunkBytes === null) {
    scanner.push(exactBuffer(bytes));
  } else {
    for (let offset = 0; offset < bytes.byteLength; offset += chunkBytes) {
      scanner.push(exactBuffer(bytes.subarray(offset, offset + chunkBytes)));
    }
  }
  return scanner.finish();
}

function descriptor(
  artifactKind,
  expectedApplicationBytes,
  overrides = {},
) {
  const pathKinds = {
    DOWNSTREAM_REQUEST: "downstream-request",
    UPSTREAM_REQUEST: "upstream-request",
    UPSTREAM_RESPONSE: "upstream-response",
    DOWNSTREAM_RESPONSE: "downstream-response",
  };
  return {
    streamId: artifactKind,
    artifactKind,
    artifactPathKind: pathKinds[artifactKind],
    captureOutcome: "COMPLETE",
    objectState: "PRESENT",
    contentType: "TEXT",
    contentEncoding: "IDENTITY",
    expectedApplicationBytes,
    ...overrides,
  };
}

function metadata(artifactKind, overrides = {}) {
  return {
    artifact_kind: artifactKind,
    capture_outcome: "COMPLETE",
    partial_reason: null,
    failure_code: null,
    body_representation: "EXACT_APPLICATION_BODY_V1",
    storage_format: "GZIP_V1",
    content_type: "TEXT",
    content_encoding: "IDENTITY",
    original_size_bytes: 12,
    stored_size_bytes: 9,
    content_sha256: "a".repeat(64),
    object_sha256: "b".repeat(64),
    storage_backend: "LOCAL",
    object_state: "PRESENT",
    captured_at: 1,
    object_state_updated_at: 1,
    last_verified_at: null,
    ...overrides,
  };
}

function parameters(overrides = {}) {
  return {
    mode: "search",
    scope: "stage",
    literal: "needle",
    caseMode: "exact",
    ...overrides,
  };
}

test("query validation preserves whitespace and enforces UTF-8 bytes and surrogate boundaries", () => {
  assert.deepEqual(validateSearchQuery(" "), { utf8Bytes: 1, codePoints: 1 });
  assert.deepEqual(validateSearchQuery("a".repeat(SEARCH_QUERY_MAX_UTF8_BYTES)), {
    utf8Bytes: SEARCH_QUERY_MAX_UTF8_BYTES,
    codePoints: SEARCH_QUERY_MAX_UTF8_BYTES,
  });
  assert.deepEqual(validateSearchQuery("😀".repeat(1_024)), {
    utf8Bytes: SEARCH_QUERY_MAX_UTF8_BYTES,
    codePoints: 1_024,
  });
  for (const [query, code] of [
    ["", "empty-query"],
    ["a".repeat(SEARCH_QUERY_MAX_UTF8_BYTES + 1), "query-byte-limit"],
    ["😀".repeat(1_024) + "a", "query-byte-limit"],
    ["\ud800", "unpaired-surrogate"],
    ["\udc00", "unpaired-surrogate"],
    ["a\ud800b", "unpaired-surrogate"],
  ]) {
    assert.throws(() => validateSearchQuery(query), (error) => error.code === code);
  }
});

test("exact and ASCII-insensitive matching retain source casing and never fold non-ASCII", () => {
  const body = "éNeedle😀needle Éé";
  const exact = scan(body, "needle");
  assert.deepEqual(
    exact.hits.map((hit) => hit.applicationByteRange),
    [{ start: 12, end: 18 }],
  );
  const insensitive = scan(body, "needle", "ascii-insensitive");
  assert.deepEqual(
    insensitive.hits.map((hit) => [
      hit.applicationByteRange.start,
      hit.applicationByteRange.end,
    ]),
    [
      [2, 8],
      [12, 18],
    ],
  );
  assert.match(insensitive.hits[0].snippet.text, /Needle/);
  assert.deepEqual(
    scan(body, "é", "ascii-insensitive").hits.map(
      (hit) => hit.applicationByteRange,
    ),
    [
      { start: 0, end: 2 },
      { start: 21, end: 23 },
    ],
  );
  assert.equal(scan(body, "É", "ascii-insensitive").hits.length, 1);
});

test("multi-byte literals and code points split at every byte retain original byte offsets", () => {
  const body = "a😀针b😀针";
  const result = scan(body, "😀针", "exact", 1);
  assert.deepEqual(
    result.hits.map((hit) => hit.applicationByteRange),
    [
      { start: 1, end: 8 },
      { start: 9, end: 16 },
    ],
  );
  assert.deepEqual(result.scanRange, { start: 0, end: 16 });
});

test("line numbers are 1-based across LF, CR, and CRLF with zero-based byte ranges", () => {
  const body = "a\nneedle\rneedle\r\nneedle";
  const result = scan(body, "needle", "exact", 2);
  assert.deepEqual(
    result.hits.map((hit) => [hit.line, hit.applicationByteRange]),
    [
      [2, { start: 2, end: 8 }],
      [3, { start: 9, end: 15 }],
      [4, { start: 17, end: 23 }],
    ],
  );
  assert.equal(scan("", "x").hits.length, 0);
  assert.equal(scan("needle", "needle").hits[0].line, 1);
});

test("overlapping matches remain deterministic across chunk boundaries", () => {
  const result = scan("aaaa", "aa", "exact", 1);
  assert.deepEqual(
    result.hits.map((hit) => hit.applicationByteRange),
    [
      { start: 0, end: 2 },
      { start: 1, end: 3 },
      { start: 2, end: 4 },
    ],
  );
});

test("snippet previews accept 160 code points, truncate over-limit, and never split emoji", () => {
  const at = scan("😀".repeat(SEARCH_SNIPPET_MAX_CODE_POINTS), "😀".repeat(160));
  assert.equal(Array.from(at.hits[0].snippet.text).length, 160);
  assert.equal(at.hits[0].snippet.truncated, false);
  assert.equal(at.hits[0].snippet.originalUtf8Bytes, 640);

  const over = scan("😀".repeat(161), "😀".repeat(161));
  assert.equal(Array.from(over.hits[0].snippet.text).length, 160);
  assert.equal(over.hits[0].snippet.truncated, true);
  assert.equal(over.hits[0].snippet.originalCodePoints, 161);
  assert.equal(over.hits[0].snippet.originalUtf8Bytes, 644);
  assert.equal(over.hits[0].snippet.matchEndCodePoint, 161);
});

test("the 200th hit stops scanning with a precise retained result and unverified range", () => {
  const scanner = new IncrementalLiteralScanner("x", "exact");
  const body = `${"x".repeat(SEARCH_MAX_HITS)}invalid-tail`;
  assert.deepEqual(scanner.push(encoded(body)), { hitCapReached: true });
  const result = scanner.result();
  assert.equal(result.hits.length, SEARCH_MAX_HITS);
  assert.equal(result.hitCapReached, true);
  assert.deepEqual(result.scanRange, { start: 0, end: SEARCH_MAX_HITS });
  assert.equal(result.hits.at(-1).applicationByteRange.end, SEARCH_MAX_HITS);
  assert.equal(result.hits.at(-1).snippet.rightContextComplete, false);
});

test("invalid body UTF-8 is fatal and never returns accumulated approximate hits", () => {
  const scanner = new IncrementalLiteralScanner("ok", "exact");
  scanner.push(encoded("ok "));
  assert.throws(
    () => scanner.push(Uint8Array.from([0xc3, 0x28]).buffer),
    (error) => error.name === "SearchBodyUtf8Error",
  );
});

test("all-stage eligibility is fixed-order and gives every skipped stage a deterministic reason", () => {
  const artifacts = [
    metadata("DOWNSTREAM_RESPONSE", { content_type: "BINARY" }),
    metadata("DOWNSTREAM_REQUEST"),
    metadata("UPSTREAM_RESPONSE", { content_encoding: "GZIP" }),
    metadata("UPSTREAM_REQUEST", {
      capture_outcome: "PARTIAL",
      partial_reason: "CLIENT_CANCELLED",
    }),
  ];
  const plan = buildSearchStagePlan(artifacts, { scope: "all" });
  assert.deepEqual(
    plan.map((entry) => [
      entry.artifactKind,
      entry.status,
      entry.reason ?? entry.stream.captureOutcome,
    ]),
    [
      ["DOWNSTREAM_REQUEST", "readable", "COMPLETE"],
      ["UPSTREAM_REQUEST", "readable", "PARTIAL"],
      ["UPSTREAM_RESPONSE", "skipped", "source-encoded"],
      ["DOWNSTREAM_RESPONSE", "skipped", "content-not-text"],
    ],
  );
  assert.deepEqual(PAYLOAD_STAGE_ORDER, [
    "DOWNSTREAM_REQUEST",
    "UPSTREAM_REQUEST",
    "UPSTREAM_RESPONSE",
    "DOWNSTREAM_RESPONSE",
  ]);

  assert.equal(
    evaluateSearchStage(metadata("DOWNSTREAM_REQUEST", { object_state: "CORRUPT" })).reason,
    "object-not-present",
  );
  assert.equal(
    evaluateSearchStage(metadata("DOWNSTREAM_REQUEST", { capture_outcome: "FAILED" })).reason,
    "capture-failed",
  );
  assert.equal(
    evaluateSearchStage(metadata("DOWNSTREAM_REQUEST", { original_size_bytes: null })).reason,
    "size-unavailable",
  );
});

test("search adapter scans readable stages sequentially with global occurrences and PARTIAL evidence", () => {
  const left = "needle left";
  const right = "right needle";
  const setup = createSearchWorkerAnalyzer(parameters({ scope: "all" }), [
    descriptor("DOWNSTREAM_REQUEST", encoder.encode(left).byteLength),
    descriptor("UPSTREAM_REQUEST", encoder.encode(right).byteLength, {
      captureOutcome: "PARTIAL",
    }),
  ]);
  assert.equal(setup.initialTerminal, null);
  assert.equal(setup.analyzer.push("DOWNSTREAM_REQUEST", encoded(left)), null);
  assert.equal(setup.analyzer.finishStream("DOWNSTREAM_REQUEST"), null);
  assert.equal(setup.analyzer.push("UPSTREAM_REQUEST", encoded(right)), null);
  const terminal = setup.analyzer.finishStream("UPSTREAM_REQUEST");
  assert.equal(terminal.completion, "complete");
  assert.equal(terminal.result.kind, "text-search");
  assert.equal(terminal.result.totalHits, 2);
  assert.deepEqual(
    terminal.result.stages.map((stage) => [
      stage.artifactKind,
      stage.hits[0].occurrence,
      stage.readVerified,
    ]),
    [
      ["DOWNSTREAM_REQUEST", 1, true],
      ["UPSTREAM_REQUEST", 2, true],
    ],
  );
  assert.equal(terminal.result.partialEvidenceWarning, true);
  assert.equal(setup.analyzer.retainedNodeCount(), 0);
});

test("search adapter rejects invalid query and invalid body without approximate results", () => {
  for (const [literal, code] of [
    ["", "empty-query"],
    ["a".repeat(SEARCH_QUERY_MAX_UTF8_BYTES + 1), "query-byte-limit"],
    ["\ud800", "unpaired-surrogate"],
  ]) {
    const setup = createSearchWorkerAnalyzer(parameters({ literal }), [
      descriptor("DOWNSTREAM_REQUEST", 0),
    ]);
    assert.equal(setup.initialTerminal.completion, "no-result");
    assert.equal(setup.initialTerminal.stopReason, code);
    assert.equal(setup.initialTerminal.result.approximateResultProduced, false);
    setup.analyzer.dispose();
  }

  const invalid = createSearchWorkerAnalyzer(parameters(), [
    descriptor("DOWNSTREAM_REQUEST", 2),
  ]);
  const terminal = invalid.analyzer.push(
    "DOWNSTREAM_REQUEST",
    Uint8Array.from([0xc3, 0x28]).buffer,
  );
  assert.equal(terminal.completion, "no-result");
  assert.equal(terminal.stopReason, "invalid-utf8");
  assert.equal(terminal.result.approximateResultProduced, false);
});

test("Worker search adapter keeps a 200-hit result but marks read unverified and releases resources", () => {
  const body = "x".repeat(SEARCH_MAX_HITS + 50);
  const output = [];
  const timers = new Map();
  const runtime = createPayloadAnalysisWorkerProtocolRuntime({
    now: () => 1_000,
    timer: {
      set: (callback) => {
        timers.set(1, callback);
        return 1;
      },
      clear: (handle) => timers.delete(handle),
    },
    emit: (message) => output.push(message),
  });
  runtime.handleMessage({
    protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
    type: "start",
    identity: {
      actionId: "search-cap",
      generation: 1,
      requestId: "018f0f55-5555-7555-8555-555555555555",
      mode: "search",
    },
    parameters: parameters({ literal: "x" }),
    streams: [descriptor("DOWNSTREAM_REQUEST", encoder.encode(body).byteLength)],
    budget: {
      maxApplicationBytes: 512 * 1024 * 1024,
      maxChunkBytes: 64 * 1024,
      remainingDeadlineMs: 120_000,
    },
  });
  runtime.handleMessage({
    protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
    type: "chunk",
    actionId: "search-cap",
    generation: 1,
    streamId: "DOWNSTREAM_REQUEST",
    sequence: 0,
    applicationByteOffset: 0,
    chunk: encoded(body),
  });
  const result = output.at(-1);
  assert.equal(result.type, "result");
  assert.equal(result.completion, "truncated");
  assert.equal(result.stopReason, "match-cap");
  assert.equal(result.result.totalHits, SEARCH_MAX_HITS);
  assert.equal(result.result.stages[0].readVerified, false);
  assert.deepEqual(result.result.stages[0].scanRange, {
    start: 0,
    end: SEARCH_MAX_HITS,
  });
  assert.deepEqual(runtime.resourceSnapshot(), {
    activeAction: 0,
    activeTimer: 0,
    retainedInputBytes: 0,
    retainedStreams: 0,
    retainedNodes: 0,
  });
});
