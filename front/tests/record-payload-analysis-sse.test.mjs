import test from "node:test";
import assert from "node:assert/strict";

import { PAYLOAD_ANALYSIS_PROTOCOL_VERSION } from "../src/pages/record/payload-analysis/contracts.ts";
import { createPayloadAnalysisWorkerProtocolRuntime } from "../src/pages/record/payload-analysis/workerProtocolRuntime.ts";
import { createSseWorkerAnalyzer } from "../src/pages/record/payload-analysis/sse/adapter.ts";
import {
  SSE_FILTER_MAX_UTF8_BYTES,
  SSE_MAX_MATCHED_RECORDS,
  sseRecordMatches,
  validateSseFilters,
} from "../src/pages/record/payload-analysis/sse/filter.ts";
import { buildSseStagePlan } from "../src/pages/record/payload-analysis/sse/eligibility.ts";
import {
  SSE_DATA_TAIL_PREVIEW_CODE_POINTS,
  SSE_EVENT_ID_PREVIEW_CODE_POINTS,
  IncrementalSseParser,
  buildSseRecordView,
} from "../src/pages/record/payload-analysis/sse/parser.ts";

const encoder = new TextEncoder();

function exactBuffer(bytes) {
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
}

function encoded(value) {
  return exactBuffer(encoder.encode(value));
}

function collect(input, options = {}) {
  const parser = new IncrementalSseParser(options.limits);
  const records = [];
  const bytes = encoder.encode(input);
  const width = options.chunkBytes ?? (bytes.byteLength || 1);
  for (let offset = 0; offset < bytes.byteLength; offset += width) {
    parser.push(exactBuffer(bytes.subarray(offset, offset + width)), (record) => {
      records.push(record);
      return true;
    });
  }
  const finish = parser.finish((record) => {
    records.push(record);
    return true;
  });
  return { records, finish, snapshot: parser.snapshot() };
}

function descriptor(
  artifactKind,
  expectedApplicationBytes,
  overrides = {},
) {
  return {
    streamId: artifactKind,
    artifactKind,
    artifactPathKind:
      artifactKind === "UPSTREAM_RESPONSE"
        ? "upstream-response"
        : "downstream-response",
    captureOutcome: "COMPLETE",
    objectState: "PRESENT",
    contentType: "TEXT",
    contentEncoding: "IDENTITY",
    expectedApplicationBytes,
    ...overrides,
  };
}

function parameters(overrides = {}) {
  return {
    mode: "events",
    direction: "upstream",
    dispatch: "all",
    event: "",
    id: "",
    data: "",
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
    original_size_bytes: 10,
    stored_size_bytes: 8,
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

test("Rust-aligned BOM, mixed terminators, fields, comments, and multi-data produce one dispatched record", () => {
  const input =
    "\ufeff: comment\r\nid: 123\revent: update\nretry: 1000\r\ndata: line1\ndata: line2\r\n\r\n";
  const { records, finish } = collect(input);
  assert.equal(records.length, 1);
  assert.deepEqual(records[0], {
    order: 1,
    rawApplicationByteRange: {
      start: 0,
      end: encoder.encode(input).byteLength,
    },
    dispatched: true,
    event: "update",
    id: "123",
    data: "line1\nline2",
    retry: 1_000,
  });
  assert.equal(finish.tail, null);
});

test("Rust raw-record fixture preserves record order/ranges and returns one exact normal EOF tail preview", () => {
  const input =
    "\ufeff: comment\r\nunknown: keep\rid: 7\nretry: 42\r\n\r\n\ndata: hello\r\rretry: 9\n";
  const { records, finish } = collect(input);
  assert.equal(records.length, 3);
  assert.deepEqual(
    records.map((record) => [
      record.order,
      record.dispatched,
      record.rawApplicationByteRange,
      record.data,
    ]),
    [
      [1, false, { start: 0, end: 47 }, ""],
      [2, false, { start: 47, end: 48 }, ""],
      [3, true, { start: 48, end: 61 }, "hello"],
    ],
  );
  assert.deepEqual(finish.tail.rawApplicationByteRange, {
    start: 61,
    end: encoder.encode(input).byteLength,
  });
  assert.equal(finish.tail.preview.text, "retry: 9\n");
  assert.equal(finish.tail.preview.truncated, false);
});

test("whole input and every-byte splits are invariant across BOM, UTF-8, CRLF, colon, and blank records", () => {
  const input = "\ufeffdata: 🚀\r\n\r\n:comment\n\nid: only\r\rdata: three\n\npartial: 尾";
  const whole = collect(input);
  const split = collect(input, { chunkBytes: 1 });
  assert.deepEqual(split.records, whole.records);
  assert.deepEqual(split.finish, whole.finish);
});

test("every blank record counts, but only a data field dispatches, including empty data", () => {
  const input =
    ":comment\n\nunknown: value\n\nid: 1\n\ndata:\n\ndata: value\n\n\n";
  const { records } = collect(input, { chunkBytes: 2 });
  assert.equal(records.length, 6);
  assert.deepEqual(
    records.map((record) => [record.dispatched, record.data]),
    [
      [false, ""],
      [false, ""],
      [false, ""],
      [true, ""],
      [true, "value"],
      [false, ""],
    ],
  );
});

test("id NUL is ignored, valid prior fields survive invalid updates, and retry is trimmed u32", () => {
  const input =
    "id: good\nid: bad\0value\nretry: 42\nretry: 4294967296\nevent: first\nevent: final\ndata: a\ndata:b\n\n";
  const { records } = collect(input);
  assert.equal(records[0].id, "good");
  assert.equal(records[0].retry, 42);
  assert.equal(records[0].event, "final");
  assert.equal(records[0].data, "a\nb");
});

test("normal EOF never dispatches an unterminated record while terminal CR can complete a blank line", () => {
  const pending = collect("data: complete\n\ndata: pending\n");
  assert.equal(pending.records.length, 1);
  assert.equal(pending.finish.tail.preview.text, "data: pending\n");

  const terminalCr = collect("data: value\r\r");
  assert.equal(terminalCr.records.length, 1);
  assert.equal(terminalCr.records[0].data, "value");
  assert.equal(terminalCr.finish.tail, null);
});

test("invalid UTF-8 fails in a line, across chunks, and in EOF tail without replacement", () => {
  const feedInvalid = new IncrementalSseParser();
  assert.throws(
    () =>
      feedInvalid.push(Uint8Array.from([0x64, 0x61, 0x74, 0x61, 0x3a, 0xff, 0x0a]).buffer, () => true),
    (error) => error.code === "invalid-utf8",
  );

  const splitInvalid = new IncrementalSseParser();
  splitInvalid.push(Uint8Array.from([0x64, 0x61, 0x74, 0x61, 0x3a, 0xf0, 0x9f]).buffer, () => true);
  assert.throws(
    () => splitInvalid.push(Uint8Array.from([0x78, 0x0a]).buffer, () => true),
    (error) => error.code === "invalid-utf8",
  );

  const eofInvalid = new IncrementalSseParser();
  eofInvalid.push(Uint8Array.from([0xf0, 0x9f]).buffer, () => true);
  assert.throws(
    () => eofInvalid.finish(() => true),
    (error) => error.code === "invalid-utf8",
  );
});

test("line, record, retained-buffer, and frame limits accept exact values and reject plus one", () => {
  assert.equal(
    collect("abcd\n\n", {
      limits: { lineBytes: 4, recordBytes: 6, retainedBufferBytes: 6, frames: 1 },
    }).records.length,
    1,
  );
  assert.throws(
    () =>
      collect("abcde\n\n", {
        limits: { lineBytes: 4, recordBytes: 7, retainedBufferBytes: 7, frames: 1 },
      }),
    (error) => error.code === "line-limit",
  );
  assert.equal(
    collect("data:x\n\n", {
      limits: { lineBytes: 6, recordBytes: 8, retainedBufferBytes: 8, frames: 1 },
    }).records.length,
    1,
  );
  assert.throws(
    () =>
      collect("data:x\n\n", {
        limits: { lineBytes: 6, recordBytes: 7, retainedBufferBytes: 8, frames: 1 },
      }),
    (error) => error.code === "record-limit",
  );

  assert.equal(
    collect("\n\n", {
      limits: { lineBytes: 1, recordBytes: 1, retainedBufferBytes: 2, frames: 2 },
    }).records.length,
    2,
  );
  assert.throws(
    () =>
      collect("\n\n\n", {
        limits: { lineBytes: 1, recordBytes: 1, retainedBufferBytes: 2, frames: 3 },
      }),
    (error) => error.code === "buffer-limit",
  );

  const frameParser = new IncrementalSseParser({
    lineBytes: 1,
    recordBytes: 1,
    retainedBufferBytes: 1,
    frames: 2,
  });
  frameParser.push(encoded("\n"), () => true);
  frameParser.push(encoded("\n"), () => true);
  assert.throws(
    () => frameParser.push(encoded("\n"), () => true),
    (error) => error.code === "frame-limit",
  );
});

test("event/id/data and EOF tail previews enforce 256/512 code points with original counts", () => {
  const event = "e".repeat(SSE_EVENT_ID_PREVIEW_CODE_POINTS + 1);
  const id = "😀".repeat(SSE_EVENT_ID_PREVIEW_CODE_POINTS);
  const data = "数".repeat(SSE_DATA_TAIL_PREVIEW_CODE_POINTS + 1);
  const { records } = collect(`event: ${event}\nid: ${id}\ndata: ${data}\n\n`);
  const view = buildSseRecordView(records[0]);
  assert.equal(Array.from(view.event.text).length, 256);
  assert.equal(view.event.truncated, true);
  assert.equal(view.event.originalCodePoints, 257);
  assert.equal(Array.from(view.id.text).length, 256);
  assert.equal(view.id.truncated, false);
  assert.equal(view.id.originalUtf8Bytes, 1_024);
  assert.equal(Array.from(view.data.text).length, 512);
  assert.equal(view.data.truncated, true);
  assert.equal(view.data.originalCodePoints, 513);

  const tailText = "尾".repeat(SSE_DATA_TAIL_PREVIEW_CODE_POINTS + 1);
  const tail = collect(tailText).finish.tail.preview;
  assert.equal(Array.from(tail.text).length, 512);
  assert.equal(tail.truncated, true);
  assert.equal(tail.originalCodePoints, 513);
  assert.equal(tail.originalUtf8Bytes, 1_539);
});

test("filters allow empty-off values, enforce 4 KiB/surrogates, and apply dispatch/event/id/data semantics", () => {
  validateSseFilters({
    dispatch: "all",
    event: "a".repeat(SSE_FILTER_MAX_UTF8_BYTES),
    id: "😀".repeat(1_024),
    data: "",
  });
  for (const [field, value, code] of [
    ["event", "a".repeat(SSE_FILTER_MAX_UTF8_BYTES + 1), "filter-byte-limit"],
    ["id", "😀".repeat(1_024) + "a", "filter-byte-limit"],
    ["data", "\ud800", "unpaired-surrogate"],
  ]) {
    assert.throws(
      () =>
        validateSseFilters({
          dispatch: "all",
          event: "",
          id: "",
          data: "",
          [field]: value,
        }),
      (error) => error.code === code && error.field === field,
    );
  }

  const record = collect("event: update\nid: 7\ndata: hello world\n\n").records[0];
  assert.equal(
    sseRecordMatches(record, {
      dispatch: "dispatched",
      event: "update",
      id: "7",
      data: "lo wo",
    }),
    true,
  );
  assert.equal(
    sseRecordMatches(record, {
      dispatch: "non-dispatched",
      event: "",
      id: "",
      data: "",
    }),
    false,
  );
  assert.equal(
    sseRecordMatches(record, {
      dispatch: "all",
      event: "Update",
      id: "",
      data: "",
    }),
    false,
  );
});

test("SSE eligibility requires actual streaming and emits fixed upstream/downstream skip reasons", () => {
  const artifacts = [
    metadata("DOWNSTREAM_RESPONSE", { content_encoding: "OTHER" }),
    metadata("UPSTREAM_RESPONSE", {
      capture_outcome: "PARTIAL",
      partial_reason: "CLIENT_CANCELLED",
    }),
  ];
  const plan = buildSseStagePlan(artifacts, "STREAMING", "both");
  assert.deepEqual(
    plan.map((entry) => [
      entry.direction,
      entry.status,
      entry.reason ?? entry.stream.captureOutcome,
    ]),
    [
      ["upstream", "readable", "PARTIAL"],
      ["downstream", "skipped", "source-encoded"],
    ],
  );
  assert.equal(
    buildSseStagePlan(artifacts, "NON_STREAMING", "upstream")[0].reason,
    "response-not-streaming",
  );
});

test("two directions keep independent 1-based order, filters, PARTIAL warning, and bounded EOF tails", () => {
  const upstream = "event: keep\ndata: needle\n\nevent: skip\ndata: other\n\ntail";
  const downstream = "event: keep\ndata: needle downstream\n\n";
  const setup = createSseWorkerAnalyzer(
    parameters({
      direction: "both",
      dispatch: "dispatched",
      event: "keep",
      data: "needle",
    }),
    [
      descriptor("UPSTREAM_RESPONSE", encoder.encode(upstream).byteLength, {
        captureOutcome: "PARTIAL",
      }),
      descriptor("DOWNSTREAM_RESPONSE", encoder.encode(downstream).byteLength),
    ],
  );
  assert.equal(setup.analyzer.push("UPSTREAM_RESPONSE", encoded(upstream)), null);
  assert.equal(setup.analyzer.finishStream("UPSTREAM_RESPONSE"), null);
  assert.equal(setup.analyzer.push("DOWNSTREAM_RESPONSE", encoded(downstream)), null);
  const terminal = setup.analyzer.finishStream("DOWNSTREAM_RESPONSE");
  assert.equal(terminal.completion, "complete");
  assert.equal(terminal.result.kind, "sse-events");
  assert.equal(terminal.result.totalMatchedRecords, 2);
  assert.equal(terminal.result.partialEvidenceWarning, true);
  assert.deepEqual(
    terminal.result.stages.map((stage) => [
      stage.direction,
      stage.matches[0].order,
      stage.readVerified,
      stage.eofTail?.preview.text ?? null,
    ]),
    [
      ["upstream", 1, true, "tail"],
      ["downstream", 1, true, null],
    ],
  );
  assert.doesNotMatch(
    JSON.stringify(terminal.result),
    /timestamp|duration|latency|pairOrdinal|terminalClassification/i,
  );
  assert.equal(setup.analyzer.retainedInputBytes(), 0);
});

test("the 1,000th matched record controlled-stops with exact range and no synthetic EOF event", () => {
  const unit = "data: x\n\n";
  const body = `${unit.repeat(SSE_MAX_MATCHED_RECORDS)}data: unread\n\n`;
  const setup = createSseWorkerAnalyzer(parameters(), [
    descriptor("UPSTREAM_RESPONSE", encoder.encode(body).byteLength),
  ]);
  const terminal = setup.analyzer.push("UPSTREAM_RESPONSE", encoded(body));
  assert.equal(terminal.completion, "truncated");
  assert.equal(terminal.stopReason, "match-cap");
  assert.equal(terminal.result.totalMatchedRecords, SSE_MAX_MATCHED_RECORDS);
  assert.equal(terminal.result.stages[0].recordsScanned, SSE_MAX_MATCHED_RECORDS);
  assert.equal(terminal.result.stages[0].readVerified, false);
  assert.equal(
    terminal.result.stages[0].scanRange.end,
    encoder.encode(unit).byteLength * SSE_MAX_MATCHED_RECORDS,
  );
  assert.equal(terminal.result.stages[0].eofTail, null);
});

test("Worker progress exposes bounded current-record retention and terminal result releases it", () => {
  const body = "data: open\n\n";
  const first = "data: open";
  const second = "\n\n";
  const output = [];
  const runtime = createPayloadAnalysisWorkerProtocolRuntime({
    now: () => 1_000,
    timer: { set: () => 1, clear: () => {} },
    emit: (message) => output.push(message),
  });
  runtime.handleMessage({
    protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
    type: "start",
    identity: {
      actionId: "sse",
      generation: 1,
      requestId: "018f0f55-5555-7555-8555-555555555555",
      mode: "events",
    },
    parameters: parameters(),
    streams: [descriptor("UPSTREAM_RESPONSE", encoder.encode(body).byteLength)],
    budget: {
      maxApplicationBytes: 512 * 1024 * 1024,
      maxChunkBytes: 64 * 1024,
      remainingDeadlineMs: 120_000,
    },
  });
  runtime.handleMessage({
    protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
    type: "chunk",
    actionId: "sse",
    generation: 1,
    streamId: "UPSTREAM_RESPONSE",
    sequence: 0,
    applicationByteOffset: 0,
    chunk: encoded(first),
  });
  assert.equal(output.at(-1).type, "progress");
  assert.equal(output.at(-1).retainedInputBytes, encoder.encode(first).byteLength);
  runtime.handleMessage({
    protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
    type: "chunk",
    actionId: "sse",
    generation: 1,
    streamId: "UPSTREAM_RESPONSE",
    sequence: 1,
    applicationByteOffset: encoder.encode(first).byteLength,
    chunk: encoded(second),
  });
  runtime.handleMessage({
    protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
    type: "eof",
    actionId: "sse",
    generation: 1,
    streamId: "UPSTREAM_RESPONSE",
    applicationBytes: encoder.encode(body).byteLength,
    readVerified: true,
  });
  assert.equal(output.at(-1).type, "result");
  assert.equal(output.at(-1).completion, "complete");
  assert.equal(output.at(-1).resources.retainedInputBytes, 0);
  assert.deepEqual(runtime.resourceSnapshot(), {
    activeAction: 0,
    activeTimer: 0,
    retainedInputBytes: 0,
    retainedStreams: 0,
    retainedNodes: 0,
  });
});
