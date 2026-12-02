import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
  isPayloadAnalysisWorkerOutputMessage,
} from "../src/pages/record/payload-analysis/contracts.ts";
import {
  JSON_DIFF_MAX_ENTRIES,
  diffJsonTrees,
} from "../src/pages/record/payload-analysis/json/diff.ts";
import { createJsonWorkerAnalyzer } from "../src/pages/record/payload-analysis/json/adapter.ts";
import {
  JSON_MAX_DEPTH,
  JSON_MAX_NODES_PER_INPUT,
  JSON_PAIR_INPUT_MAX_BYTES,
  JSON_PATH_PREVIEW_CODE_POINTS,
  JSON_SCALAR_PREVIEW_CODE_POINTS,
  JSON_SINGLE_INPUT_MAX_BYTES,
  IncrementalJsonTreeBuilder,
  buildJsonInspectResult,
} from "../src/pages/record/payload-analysis/json/tree.ts";
import { createPayloadAnalysisWorkerProtocolRuntime } from "../src/pages/record/payload-analysis/workerProtocolRuntime.ts";

const encoder = new TextEncoder();

function exactBuffer(bytes) {
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
}

function encoded(value) {
  return exactBuffer(encoder.encode(value));
}

function tree(value, chunkBytes = null) {
  const builder = new IncrementalJsonTreeBuilder();
  const bytes = encoder.encode(value);
  if (!chunkBytes) {
    builder.push(exactBuffer(bytes));
  } else {
    for (let offset = 0; offset < bytes.byteLength; offset += chunkBytes) {
      builder.push(exactBuffer(bytes.subarray(offset, offset + chunkBytes)));
    }
  }
  return builder.finish();
}

function descriptor(
  streamId,
  expectedApplicationBytes,
  captureOutcome = "COMPLETE",
) {
  return {
    streamId,
    artifactKind:
      streamId === "left" ? "DOWNSTREAM_REQUEST" : "UPSTREAM_REQUEST",
    artifactPathKind:
      streamId === "left" ? "downstream-request" : "upstream-request",
    captureOutcome,
    objectState: "PRESENT",
    contentType: "JSON",
    contentEncoding: "IDENTITY",
    expectedApplicationBytes,
  };
}

function compareParameters(overrides = {}) {
  return {
    mode: "compare",
    pair: "request",
    leftStreamId: "left",
    rightStreamId: "right",
    leftWireFamily: "OPENAI",
    rightWireFamily: "OPENAI",
    sameWire: true,
    streamingResponse: false,
    ...overrides,
  };
}

function finishAnalyzer(analyzer, values) {
  let terminal = null;
  for (const [streamId, value] of values) {
    terminal = analyzer.push(streamId, encoded(value));
    assert.equal(terminal, null);
    terminal = analyzer.finishStream(streamId);
  }
  return terminal;
}

test("incremental strict JSON preserves every scalar kind, numeric lexeme, escape, and split UTF-8 token", () => {
  const source =
    '{"null":null,"bool":true,"text":"line\\n😀","large":900719925474099312345,"numbers":[1,1.0,1e0],"object":{}}';
  const parsed = tree(source, 1);
  const inspect = buildJsonInspectResult(parsed);

  assert.equal(inspect.totalNodes, 10);
  assert.equal(inspect.sourceBytes, encoder.encode(source).byteLength);
  assert.equal(inspect.sourceCodePoints, Array.from(source).length);
  assert.equal(inspect.canonicalText, source);
  assert.deepEqual(
    inspect.nodes
      .filter((node) => node.type === "number")
      .map((node) => node.scalar.text),
    ["900719925474099312345", "1", "1.0", "1e0"],
  );
  assert.equal(
    inspect.nodes.find((node) => node.path.text === "/text").scalar.text,
    "line\n😀",
  );
});

test("strict grammar rejects trailing data, trailing commas, malformed numbers/literals/escapes, and incomplete input", () => {
  for (const source of [
    "{} []",
    '{"a":1,}',
    "[1,]",
    "01",
    "1.",
    "1e",
    "tru",
    '"\\x"',
    '"line\nfeed"',
    '{"a":',
    "",
  ]) {
    assert.throws(
      () => tree(source, 1),
      (error) => error.code === "invalid-grammar",
      source,
    );
  }
});

test("fatal UTF-8 and duplicate keys fail with structured evidence paths", () => {
  const invalidUtf8 = new IncrementalJsonTreeBuilder();
  assert.throws(
    () => invalidUtf8.push(Uint8Array.from([0x22, 0xc3, 0x28, 0x22]).buffer),
    (error) => error.code === "invalid-utf8",
  );

  assert.throws(
    () => tree('{"a":1,"a":2}'),
    (error) =>
      error.code === "duplicate-key" && error.path?.text === "/a",
  );
  assert.throws(
    () => tree('{"outer":{"a/b~c":1,"a/b~c":2}}'),
    (error) =>
      error.code === "duplicate-key" &&
      error.path?.text === "/outer/a~1b~0c",
  );
});

test("same-type values use decoded strings and exact numeric lexemes while type changes stay distinct", () => {
  const decodedEqual = diffJsonTrees(
    tree('{"s":"a","ordered":{"a":1,"b":2}}'),
    tree('{"ordered":{"b":2,"a":1},"s":"\\u0061"}'),
    { leftPartial: false, rightPartial: false },
  );
  assert.equal(decodedEqual.differencesReturned, 0);

  const changed = diffJsonTrees(
    tree('{"n":1,"m":1.0,"e":1e0,"big":900719925474099312345,"typed":1}'),
    tree('{"n":1.0,"m":1e0,"e":1,"big":900719925474099312346,"typed":"1"}'),
    { leftPartial: false, rightPartial: false },
  );
  assert.deepEqual(
    changed.entries.map((entry) => [
      entry.path.text,
      entry.kind,
      entry.left?.scalar?.text,
      entry.right?.scalar?.text,
    ]),
    [
      ["/big", "value-change", "900719925474099312345", "900719925474099312346"],
      ["/e", "value-change", "1e0", "1"],
      ["/m", "value-change", "1.0", "1e0"],
      ["/n", "value-change", "1", "1.0"],
      ["/typed", "type-change", "1", "1"],
    ],
  );
});

test("objects are unordered, arrays compare by index, and JSON Pointer escaping is exact", () => {
  const reordered = diffJsonTrees(
    tree('{"a":1,"b":2}'),
    tree('{"b":2,"a":1}'),
    { leftPartial: false, rightPartial: false },
  );
  assert.equal(reordered.differencesReturned, 0);

  const inserted = diffJsonTrees(tree('["a","b"]'), tree('["x","a","b"]'), {
    leftPartial: false,
    rightPartial: false,
  });
  assert.deepEqual(
    inserted.entries.map((entry) => [entry.path.text, entry.kind]),
    [
      ["/0", "value-change"],
      ["/1", "value-change"],
      ["/2", "added"],
    ],
  );

  const escaped = diffJsonTrees(tree('{"a/b~c":1}'), tree('{"a/b~c":2}'), {
    leftPartial: false,
    rightPartial: false,
  });
  assert.equal(escaped.entries[0].path.text, "/a~1b~0c");
});

test("PARTIAL missing paths are indeterminate instead of definite add/remove", () => {
  const leftPartial = diffJsonTrees(tree("{}"), tree('{"later":1}'), {
    leftPartial: true,
    rightPartial: false,
  });
  assert.deepEqual(
    [
      leftPartial.entries[0].kind,
      leftPartial.entries[0].uncertainty,
    ],
    ["indeterminate", "left-partial"],
  );

  const rightPartial = diffJsonTrees(tree('{"later":1}'), tree("{}"), {
    leftPartial: false,
    rightPartial: true,
  });
  assert.deepEqual(
    [
      rightPartial.entries[0].kind,
      rightPartial.entries[0].uncertainty,
    ],
    ["indeterminate", "right-partial"],
  );
});

test("diff cap is complete at 2,000 and deterministically truncated over 2,000", () => {
  const leftAt = `[${Array(JSON_DIFF_MAX_ENTRIES).fill("0").join(",")}]`;
  const rightAt = `[${Array(JSON_DIFF_MAX_ENTRIES).fill("1").join(",")}]`;
  const atLimit = diffJsonTrees(tree(leftAt), tree(rightAt), {
    leftPartial: false,
    rightPartial: false,
  });
  assert.equal(atLimit.differencesReturned, JSON_DIFF_MAX_ENTRIES);
  assert.equal(atLimit.truncated, false);

  const leftOver = `[${Array(JSON_DIFF_MAX_ENTRIES + 1).fill("0").join(",")}]`;
  const rightOver = `[${Array(JSON_DIFF_MAX_ENTRIES + 1).fill("1").join(",")}]`;
  const overLimit = diffJsonTrees(tree(leftOver), tree(rightOver), {
    leftPartial: false,
    rightPartial: false,
  });
  assert.equal(overLimit.differencesReturned, JSON_DIFF_MAX_ENTRIES);
  assert.equal(overLimit.truncated, true);
  assert.equal(overLimit.moreDifferencesExist, true);
});

test("path and scalar previews enforce code-point limits and retain original byte/character counts", () => {
  const atPathKey = "p".repeat(JSON_PATH_PREVIEW_CODE_POINTS - 1);
  const overPathKey = `${atPathKey}😀`;
  const atScalar = "s".repeat(JSON_SCALAR_PREVIEW_CODE_POINTS);
  const overScalar = `${atScalar}😀`;
  const inspect = buildJsonInspectResult(
    tree(JSON.stringify({ [atPathKey]: atScalar, [overPathKey]: overScalar })),
  );
  const atPath = inspect.nodes.find((node) => node.path.originalCodePoints === 1_024);
  const overPath = inspect.nodes.find((node) => node.path.originalCodePoints === 1_025);
  const atValue = inspect.nodes.find(
    (node) => node.scalar?.originalCodePoints === 256,
  );
  const overValue = inspect.nodes.find(
    (node) => node.scalar?.originalCodePoints === 257,
  );
  assert.equal(atPath.path.truncated, false);
  assert.equal(overPath.path.truncated, true);
  assert.equal(overPath.path.text.length, JSON_PATH_PREVIEW_CODE_POINTS);
  assert.equal(overPath.path.originalUtf8Bytes, 1_028);
  assert.equal(atValue.scalar.truncated, false);
  assert.equal(overValue.scalar.truncated, true);
  assert.equal(Array.from(overValue.scalar.text).length, 256);
  assert.equal(overValue.scalar.originalUtf8Bytes, 260);
});

test("depth 128 and 100,000 nodes are accepted while the next unit is rejected", () => {
  const nested = (depth) => `${"[".repeat(depth)}0${"]".repeat(depth)}`;
  const atDepth = tree(nested(JSON_MAX_DEPTH));
  assert.equal(atDepth.maxDepth, JSON_MAX_DEPTH);
  assert.throws(
    () => tree(nested(JSON_MAX_DEPTH + 1)),
    (error) => error.code === "depth-limit",
  );

  const atNodes = tree(
    `[${Array(JSON_MAX_NODES_PER_INPUT - 1).fill("null").join(",")}]`,
  );
  assert.equal(atNodes.nodes.length, JSON_MAX_NODES_PER_INPUT);
  assert.throws(
    () =>
      tree(`[${Array(JSON_MAX_NODES_PER_INPUT).fill("null").join(",")}]`),
    (error) => error.code === "node-limit",
  );
});

test("single 8 MiB and pair 16 MiB byte limits accept at-limit and reject over-limit before approximation", () => {
  const atLimitSource = `"${"a".repeat(JSON_SINGLE_INPUT_MAX_BYTES - 2)}"`;
  const atLimit = tree(atLimitSource);
  assert.equal(atLimit.sourceBytes, JSON_SINGLE_INPUT_MAX_BYTES);
  const over = new IncrementalJsonTreeBuilder();
  assert.throws(
    () => over.push(encoded(`${atLimitSource} `)),
    (error) => error.code === "byte-limit",
  );

  const atPair = createJsonWorkerAnalyzer(compareParameters(), [
    descriptor("left", JSON_PAIR_INPUT_MAX_BYTES / 2),
    descriptor("right", JSON_PAIR_INPUT_MAX_BYTES / 2),
  ]);
  assert.equal(atPair.initialTerminal, null);
  atPair.analyzer.dispose();

  const overPair = createJsonWorkerAnalyzer(compareParameters(), [
    descriptor("left", JSON_PAIR_INPUT_MAX_BYTES / 2),
    descriptor("right", JSON_PAIR_INPUT_MAX_BYTES / 2 + 1),
  ]);
  assert.equal(overPair.initialTerminal.completion, "resource-stop");
  assert.equal(overPair.initialTerminal.stopReason, "pair-byte-limit");
  assert.equal(
    overPair.initialTerminal.result.approximateResultProduced,
    false,
  );
  overPair.analyzer.dispose();
});

test("inspect accepts a verified complete JSON PARTIAL prefix with warning and rejects an incomplete prefix", () => {
  const validValue = '{"saved":true}';
  const valid = createJsonWorkerAnalyzer(
    { mode: "inspect", stage: "DOWNSTREAM_REQUEST" },
    [descriptor("left", encoder.encode(validValue).byteLength, "PARTIAL")],
  );
  const terminal = finishAnalyzer(valid.analyzer, [["left", validValue]]);
  assert.equal(terminal.completion, "complete");
  assert.equal(terminal.result.kind, "json-inspect");
  assert.equal(terminal.result.captureOutcome, "PARTIAL");
  assert.equal(terminal.result.partialEvidenceWarning, true);
  assert.equal(terminal.result.readVerified, true);
  assert.equal(valid.analyzer.retainedNodeCount(), 0);

  const invalidValue = '{"saved":';
  const invalid = createJsonWorkerAnalyzer(
    { mode: "inspect", stage: "DOWNSTREAM_REQUEST" },
    [descriptor("left", encoder.encode(invalidValue).byteLength, "PARTIAL")],
  );
  const invalidTerminal = finishAnalyzer(invalid.analyzer, [
    ["left", invalidValue],
  ]);
  assert.equal(invalidTerminal.completion, "no-result");
  assert.equal(invalidTerminal.result.code, "invalid-grammar");
  assert.equal(invalidTerminal.result.approximateResultProduced, false);
});

test("compare adapter limits diff to same-wire non-streaming pairs and releases both input trees", () => {
  const leftValue = '{"a":1}';
  const rightValue = '{"a":2}';
  const streams = [
    descriptor("left", encoder.encode(leftValue).byteLength),
    descriptor("right", encoder.encode(rightValue).byteLength),
  ];
  const sameWire = createJsonWorkerAnalyzer(compareParameters(), streams);
  const diff = finishAnalyzer(sameWire.analyzer, [
    ["left", leftValue],
    ["right", rightValue],
  ]);
  assert.equal(diff.result.kind, "json-diff");
  assert.equal(diff.result.differences[0].kind, "value-change");
  assert.equal(diff.retainedNodes, 0);
  assert.equal(sameWire.analyzer.retainedNodeCount(), 0);

  const crossWire = createJsonWorkerAnalyzer(
    compareParameters({
      rightWireFamily: "ANTHROPIC",
      sameWire: false,
    }),
    streams,
  );
  const sideBySide = finishAnalyzer(crossWire.analyzer, [
    ["left", leftValue],
    ["right", rightValue],
  ]);
  assert.equal(sideBySide.result.kind, "json-side-by-side");
  assert.equal(sideBySide.result.reason, "cross-wire");
  assert.equal(sideBySide.result.diffPerformed, false);

  const streamingResponse = createJsonWorkerAnalyzer(
    compareParameters({ pair: "response", streamingResponse: true }),
    streams,
  );
  const streamingSideBySide = finishAnalyzer(streamingResponse.analyzer, [
    ["left", leftValue],
    ["right", rightValue],
  ]);
  assert.equal(streamingSideBySide.result.reason, "streaming-response");
  assert.equal(streamingSideBySide.result.diffPerformed, false);
});

test("Worker adapter reports verified reads with truncated analysis and zero active resources at diff cap", () => {
  const count = JSON_DIFF_MAX_ENTRIES + 1;
  const leftValue = `[${Array(count).fill("0").join(",")}]`;
  const rightValue = `[${Array(count).fill("1").join(",")}]`;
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
      actionId: "json-diff",
      generation: 1,
      requestId: "018f0f55-5555-7555-8555-555555555555",
      mode: "compare",
    },
    parameters: compareParameters(),
    streams: [
      descriptor("left", encoder.encode(leftValue).byteLength),
      descriptor("right", encoder.encode(rightValue).byteLength),
    ],
    budget: {
      maxApplicationBytes: 512 * 1024 * 1024,
      maxChunkBytes: 64 * 1024,
      remainingDeadlineMs: 120_000,
    },
  });
  for (const [streamId, value] of [
    ["left", leftValue],
    ["right", rightValue],
  ]) {
    const chunk = encoded(value);
    runtime.handleMessage({
      protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
      type: "chunk",
      actionId: "json-diff",
      generation: 1,
      streamId,
      sequence: 0,
      applicationByteOffset: 0,
      chunk,
    });
    runtime.handleMessage({
      protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
      type: "eof",
      actionId: "json-diff",
      generation: 1,
      streamId,
      applicationBytes: chunk.byteLength,
      readVerified: true,
    });
  }
  const result = output.at(-1);
  assert.equal(isPayloadAnalysisWorkerOutputMessage(result), true);
  assert.equal(result.completion, "truncated");
  assert.equal(result.stopReason, "diff-cap");
  assert.equal(result.result.sides.left.readVerified, true);
  assert.equal(result.result.sides.right.readVerified, true);
  assert.equal(result.result.analysisComplete, false);
  assert.equal(result.resources.retainedNodes, 0);
  assert.deepEqual(runtime.resourceSnapshot(), {
    activeAction: 0,
    activeTimer: 0,
    retainedInputBytes: 0,
    retainedStreams: 0,
    retainedNodes: 0,
  });
});

test("JSON evidence modules never call JSON.parse", async () => {
  for (const path of [
    "front/src/pages/record/payload-analysis/json/tokenizer.ts",
    "front/src/pages/record/payload-analysis/json/tree.ts",
    "front/src/pages/record/payload-analysis/json/diff.ts",
    "front/src/pages/record/payload-analysis/json/adapter.ts",
  ]) {
    const source = await readFile(new URL(`../../${path}`, import.meta.url), "utf8");
    assert.doesNotMatch(source, /JSON\s*\.\s*parse\s*\(/, path);
  }
});
