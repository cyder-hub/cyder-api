import test from "node:test";
import assert from "node:assert/strict";

import {
  PAYLOAD_ANALYSIS_DEADLINE_MS,
  PAYLOAD_ANALYSIS_MAX_APPLICATION_BYTES,
  PAYLOAD_ANALYSIS_MAX_CHUNK_BYTES,
  PayloadAnalysisBudget,
} from "../src/pages/record/payload-analysis/budget.ts";
import { detectPayloadAnalysisCapabilities } from "../src/pages/record/payload-analysis/capabilities.ts";
import {
  PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
  isPayloadAnalysisWorkerInputMessage,
  isPayloadAnalysisWorkerOutputMessage,
} from "../src/pages/record/payload-analysis/contracts.ts";
import { createPayloadAnalysisWorkerClient } from "../src/pages/record/payload-analysis/workerClient.ts";
import { createPayloadAnalysisWorkerProtocolRuntime } from "../src/pages/record/payload-analysis/workerProtocolRuntime.ts";

const REQUEST_ID = "018f0f55-5555-7555-8555-555555555555";

class FakeClock {
  nowValue = 1_000;
  nextId = 1;
  timers = new Map();

  now = () => this.nowValue;

  timer = {
    set: (callback, delayMs) => {
      const id = this.nextId++;
      this.timers.set(id, {
        callback,
        due: this.nowValue + Math.max(0, delayMs),
      });
      return id;
    },
    clear: (id) => {
      this.timers.delete(id);
    },
  };

  advance(milliseconds) {
    const target = this.nowValue + milliseconds;
    while (true) {
      const next = [...this.timers.entries()]
        .filter(([, timer]) => timer.due <= target)
        .sort((left, right) => left[1].due - right[1].due)[0];
      if (!next) break;
      this.timers.delete(next[0]);
      this.nowValue = next[1].due;
      next[1].callback();
    }
    this.nowValue = target;
  }
}

class ProtocolWorker {
  constructor(clock) {
    this.clock = clock;
    this.listeners = {
      message: new Set(),
      error: new Set(),
      messageerror: new Set(),
    };
    this.sent = [];
    this.terminated = false;
    this.runtime = createPayloadAnalysisWorkerProtocolRuntime({
      now: clock.now,
      timer: clock.timer,
      emit: (message) => this.emit(message),
    });
  }

  postMessage(message, transfer = []) {
    const cloned = structuredClone(message, { transfer });
    this.sent.push({
      type: cloned.type,
      actionId:
        cloned.type === "start" ? cloned.identity.actionId : cloned.actionId,
      generation:
        cloned.type === "start" ? cloned.identity.generation : cloned.generation,
      chunkBytes: cloned.type === "chunk" ? cloned.chunk.byteLength : 0,
    });
    this.runtime.handleMessage(cloned);
  }

  addEventListener(type, listener) {
    this.listeners[type].add(listener);
  }

  removeEventListener(type, listener) {
    this.listeners[type].delete(listener);
  }

  emit(message) {
    for (const listener of this.listeners.message) {
      listener({ data: structuredClone(message) });
    }
  }

  emitError() {
    for (const listener of this.listeners.error) listener({ type: "error" });
  }

  terminate() {
    this.terminated = true;
    this.runtime.dispose();
  }
}

class ResultWorker extends ProtocolWorker {
  constructor(clock, resultFactory) {
    super(clock);
    this.resultFactory = resultFactory;
    this.identity = null;
    this.mode = null;
    this.totalApplicationBytesProcessed = 0;
  }

  postMessage(message, transfer = []) {
    const cloned = structuredClone(message, { transfer });
    this.sent.push({ type: cloned.type });
    if (cloned.type === "start") {
      this.identity = cloned.identity;
      this.mode = cloned.identity.mode;
    } else if (cloned.type === "chunk") {
      this.totalApplicationBytesProcessed += cloned.chunk.byteLength;
      this.emit({
        protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
        type: "progress",
        actionId: this.identity.actionId,
        generation: this.identity.generation,
        streamId: cloned.streamId,
        applicationBytesProcessed:
          cloned.applicationByteOffset + cloned.chunk.byteLength,
        totalApplicationBytesProcessed: this.totalApplicationBytesProcessed,
        retainedInputBytes: 0,
      });
    } else if (cloned.type === "eof" && this.resultFactory) {
      const result = this.resultFactory(this.identity, this.mode);
      this.emit(result);
    }
  }
}

class ControlledAckWorker extends ResultWorker {
  constructor(clock, resultFactory) {
    super(clock, resultFactory);
    this.pendingChunks = [];
  }

  postMessage(message, transfer = []) {
    const cloned = structuredClone(message, { transfer });
    this.sent.push({
      type: cloned.type,
      chunkBytes: cloned.type === "chunk" ? cloned.chunk.byteLength : 0,
    });
    if (cloned.type === "start") {
      this.identity = cloned.identity;
      this.mode = cloned.identity.mode;
    } else if (cloned.type === "chunk") {
      this.pendingChunks.push({
        streamId: cloned.streamId,
        applicationBytesProcessed:
          cloned.applicationByteOffset + cloned.chunk.byteLength,
        chunkBytes: cloned.chunk.byteLength,
      });
    } else if (cloned.type === "eof" && this.resultFactory) {
      this.emit(this.resultFactory(this.identity, this.mode));
    }
  }

  acknowledgeNextChunk() {
    const chunk = this.pendingChunks.shift();
    assert.ok(chunk);
    this.totalApplicationBytesProcessed += chunk.chunkBytes;
    this.emit({
      protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
      type: "progress",
      actionId: this.identity.actionId,
      generation: this.identity.generation,
      streamId: chunk.streamId,
      applicationBytesProcessed: chunk.applicationBytesProcessed,
      totalApplicationBytesProcessed: this.totalApplicationBytesProcessed,
      retainedInputBytes: 0,
    });
  }
}

function supportedCapabilities() {
  return { supported: true };
}

function headers() {
  return {
    contentType: "application/json",
    httpContentEncoding: "gzip",
    contentDisposition: "",
  };
}

function chunkReader(chunkSizes, detachedLengths = []) {
  return async (options) => {
    let applicationBytesRead = 0;
    for (const size of chunkSizes) {
      if (options.signal.aborted) {
        return {
          completion: "cancelled",
          applicationBytesRead,
          expectedApplicationBytes: options.expectedApplicationBytes,
          readVerified: false,
          metadataRefreshRequired: false,
          headers: headers(),
        };
      }
      const chunk = new ArrayBuffer(size);
      const chunkBytes = chunk.byteLength;
      const decision = await options.onChunk(chunk, {
        applicationBytesRead: applicationBytesRead + chunkBytes,
        expectedApplicationBytes: options.expectedApplicationBytes,
      });
      detachedLengths.push(chunk.byteLength);
      applicationBytesRead += chunkBytes;
      if (decision?.type === "stop") {
        return {
          completion: "controlled-stop",
          applicationBytesRead,
          expectedApplicationBytes: options.expectedApplicationBytes,
          readVerified: false,
          metadataRefreshRequired: false,
          stopReason: decision.reason,
          headers: headers(),
        };
      }
    }
    return {
      completion: "verified",
      applicationBytesRead,
      expectedApplicationBytes: options.expectedApplicationBytes,
      readVerified: true,
      metadataRefreshRequired: true,
      headers: headers(),
    };
  };
}

function stream(
  id = "stage-1",
  expectedApplicationBytes = 3,
  artifactKind = "DOWNSTREAM_REQUEST",
) {
  const pathKinds = {
    DOWNSTREAM_REQUEST: "downstream-request",
    UPSTREAM_REQUEST: "upstream-request",
    UPSTREAM_RESPONSE: "upstream-response",
    DOWNSTREAM_RESPONSE: "downstream-response",
  };
  return {
    streamId: id,
    artifactKind,
    artifactPathKind: pathKinds[artifactKind],
    captureOutcome: "COMPLETE",
    objectState: "PRESENT",
    contentType: "JSON",
    contentEncoding: "IDENTITY",
    expectedApplicationBytes,
  };
}

function parameters(mode, suffix = "") {
  if (mode === "inspect") {
    return { mode, stage: "DOWNSTREAM_REQUEST" };
  }
  if (mode === "compare") {
    return {
      mode,
      pair: "request",
      leftStreamId: `left${suffix}`,
      rightStreamId: `right${suffix}`,
      leftWireFamily: "OPENAI",
      rightWireFamily: "OPENAI",
      sameWire: true,
      streamingResponse: false,
    };
  }
  if (mode === "search") {
    return {
      mode,
      scope: "stage",
      literal: `needle${suffix}`,
      caseMode: "exact",
    };
  }
  return {
    mode,
    direction: "upstream",
    dispatch: "all",
    event: "",
    id: "",
    data: suffix,
  };
}

function startMessage(options = {}) {
  const maxApplicationBytes = options.maxApplicationBytes ?? 10;
  const remainingDeadlineMs = options.remainingDeadlineMs ?? 120_000;
  const expectedApplicationBytes = options.expectedApplicationBytes ?? 3;
  return {
    protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
    type: "start",
    identity: {
      actionId: options.actionId ?? "action-1",
      generation: options.generation ?? 1,
      requestId: REQUEST_ID,
      mode: "inspect",
    },
    parameters: parameters("inspect"),
    streams: [stream("stage-1", expectedApplicationBytes)],
    budget: {
      maxApplicationBytes,
      maxChunkBytes: PAYLOAD_ANALYSIS_MAX_CHUNK_BYTES,
      remainingDeadlineMs,
    },
  };
}

function resultMessage(identity, mode, marker, completion = "complete") {
  return {
    protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
    type: "result",
    actionId: identity.actionId,
    generation: identity.generation,
    mode,
    completion,
    stopReason: completion === "truncated" ? "result-cap" : null,
    result: { kind: `${mode}-result`, marker },
    resources: {
      retainedInputBytes: 0,
      retainedNodes: 0,
      retainedResults: 1,
    },
  };
}

test("shared budget constants enforce at-limit bytes and monotonic deadline without allocation", () => {
  const budget = new PayloadAnalysisBudget(1_000);
  assert.equal(PAYLOAD_ANALYSIS_MAX_CHUNK_BYTES, 64 * 1024);
  assert.equal(PAYLOAD_ANALYSIS_MAX_APPLICATION_BYTES, 512 * 1024 * 1024);
  assert.equal(PAYLOAD_ANALYSIS_DEADLINE_MS, 120_000);
  assert.equal(
    budget.reserve(PAYLOAD_ANALYSIS_MAX_APPLICATION_BYTES, 1_001),
    null,
  );
  assert.equal(budget.snapshot().applicationBytes, PAYLOAD_ANALYSIS_MAX_APPLICATION_BYTES);
  assert.equal(budget.reserve(1, 1_002), "byte-cap");
  assert.equal(budget.reserve(0, 121_000), "deadline");
  assert.equal(budget.remainingDeadlineMs(121_001), 0);
});

test("capability detection disables analysis for each missing baseline without fallback", () => {
  const base = {
    Worker: class {},
    fetch: () => {},
    Response: { prototype: { body: null } },
    ReadableStream: class {},
    AbortController: class {},
    TextDecoder,
    structuredClone,
  };
  assert.deepEqual(detectPayloadAnalysisCapabilities(base), { supported: true });

  for (const [field, reason, replacement] of [
    ["Worker", "module-worker-unavailable", undefined],
    ["fetch", "fetch-stream-unavailable", undefined],
    ["ReadableStream", "fetch-stream-unavailable", undefined],
    ["Response", "fetch-stream-unavailable", { prototype: {} }],
    ["AbortController", "abort-controller-unavailable", undefined],
    ["TextDecoder", "fatal-text-decoder-unavailable", undefined],
    [
      "structuredClone",
      "transferable-array-buffer-unavailable",
      (value) => value,
    ],
  ]) {
    assert.deepEqual(
      detectPayloadAnalysisCapabilities({ ...base, [field]: replacement }),
      { supported: false, reason },
    );
  }
  class NonFatalDecoder {
    decode() {
      return "replacement";
    }
  }
  assert.deepEqual(
    detectPayloadAnalysisCapabilities({ ...base, TextDecoder: NonFatalDecoder }),
    { supported: false, reason: "fatal-text-decoder-unavailable" },
  );
});

test("Worker protocol consumes ordered JSON chunks without retaining raw bytes and releases on EOF", () => {
  const clock = new FakeClock();
  const output = [];
  const runtime = createPayloadAnalysisWorkerProtocolRuntime({
    now: clock.now,
    timer: clock.timer,
    emit: (message) => output.push(message),
  });
  runtime.handleMessage(startMessage());
  runtime.handleMessage({
    protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
    type: "chunk",
    actionId: "action-1",
    generation: 1,
    streamId: "stage-1",
    sequence: 0,
    applicationByteOffset: 0,
    chunk: Uint8Array.from([0x5b, 0x30]).buffer,
  });
  runtime.handleMessage({
    protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
    type: "chunk",
    actionId: "action-1",
    generation: 1,
    streamId: "stage-1",
    sequence: 1,
    applicationByteOffset: 2,
    chunk: Uint8Array.from([0x5d]).buffer,
  });
  assert.deepEqual(runtime.resourceSnapshot(), {
    activeAction: 1,
    activeTimer: 1,
    retainedInputBytes: 0,
    retainedStreams: 1,
    retainedNodes: 2,
  });
  assert.deepEqual(
    output.filter((message) => message.type === "progress").map((message) => [
      message.applicationBytesProcessed,
      message.totalApplicationBytesProcessed,
      message.retainedInputBytes,
    ]),
    [
      [2, 2, 0],
      [3, 3, 0],
    ],
  );
  runtime.handleMessage({
    protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
    type: "eof",
    actionId: "action-1",
    generation: 1,
    streamId: "stage-1",
    applicationBytes: 3,
    readVerified: true,
  });
  assert.equal(output.at(-1).type, "result");
  assert.equal(output.at(-1).completion, "complete");
  assert.equal(output.at(-1).result.kind, "json-inspect");
  assert.deepEqual(runtime.resourceSnapshot(), {
    activeAction: 0,
    activeTimer: 0,
    retainedInputBytes: 0,
    retainedStreams: 0,
    retainedNodes: 0,
  });
});

test("Worker rebuilds the transferred remaining deadline on its realm-local monotonic clock", () => {
  const workerClock = new FakeClock();
  workerClock.nowValue = 900_000;
  const output = [];
  const runtime = createPayloadAnalysisWorkerProtocolRuntime({
    now: workerClock.now,
    timer: workerClock.timer,
    emit: (message) => output.push(message),
  });
  const message = startMessage({ remainingDeadlineMs: 1_000 });
  assert.equal(isPayloadAnalysisWorkerInputMessage(message), true);
  assert.equal(
    isPayloadAnalysisWorkerInputMessage({
      ...message,
      budget: {
        ...message.budget,
        remainingDeadlineMs: PAYLOAD_ANALYSIS_DEADLINE_MS + 1,
      },
    }),
    false,
  );
  assert.equal(
    isPayloadAnalysisWorkerInputMessage({
      ...message,
      budget: {
        maxApplicationBytes: message.budget.maxApplicationBytes,
        maxChunkBytes: message.budget.maxChunkBytes,
        deadlineAtMonotonicMs: 121_000,
      },
    }),
    false,
  );

  runtime.handleMessage(structuredClone(message));
  workerClock.advance(999);
  assert.equal(runtime.resourceSnapshot().activeAction, 1);
  assert.equal(output.length, 0);
  workerClock.advance(1);
  assert.equal(output.at(-1).code, "deadline");
  assert.deepEqual(runtime.resourceSnapshot(), {
    activeAction: 0,
    activeTimer: 0,
    retainedInputBytes: 0,
    retainedStreams: 0,
    retainedNodes: 0,
  });
});

test("Worker protocol rejects ordering, stream-size, byte-cap, and deadline violations", () => {
  for (const [mutate, expectedCode] of [
    [
      (runtime) =>
        runtime.handleMessage({
          protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
          type: "chunk",
          actionId: "action-1",
          generation: 1,
          streamId: "stage-1",
          sequence: 1,
          applicationByteOffset: 0,
          chunk: new ArrayBuffer(1),
        }),
      "protocol",
    ],
    [
      (runtime) =>
        runtime.handleMessage({
          protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
          type: "chunk",
          actionId: "action-1",
          generation: 1,
          streamId: "stage-1",
          sequence: 0,
          applicationByteOffset: 0,
          chunk: new ArrayBuffer(4),
        }),
      "stream-size",
    ],
  ]) {
    const clock = new FakeClock();
    const output = [];
    const runtime = createPayloadAnalysisWorkerProtocolRuntime({
      now: clock.now,
      timer: clock.timer,
      emit: (message) => output.push(message),
    });
    runtime.handleMessage(startMessage());
    mutate(runtime);
    assert.equal(output.at(-1).code, expectedCode);
    assert.equal(runtime.resourceSnapshot().activeAction, 0);
  }

  const byteClock = new FakeClock();
  const byteOutput = [];
  const byteRuntime = createPayloadAnalysisWorkerProtocolRuntime({
    now: byteClock.now,
    timer: byteClock.timer,
    emit: (message) => byteOutput.push(message),
  });
  byteRuntime.handleMessage(
    startMessage({ maxApplicationBytes: 2, expectedApplicationBytes: 3 }),
  );
  for (const [sequence, offset, size] of [
    [0, 0, 2],
    [1, 2, 1],
  ]) {
    byteRuntime.handleMessage({
      protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
      type: "chunk",
      actionId: "action-1",
      generation: 1,
      streamId: "stage-1",
      sequence,
      applicationByteOffset: offset,
      chunk:
        sequence === 0
          ? Uint8Array.from([0x5b, 0x30]).buffer
          : Uint8Array.from([0x5d]).buffer,
    });
  }
  assert.equal(byteOutput.at(-1).code, "byte-cap");

  const deadlineClock = new FakeClock();
  const deadlineOutput = [];
  const deadlineRuntime = createPayloadAnalysisWorkerProtocolRuntime({
    now: deadlineClock.now,
    timer: deadlineClock.timer,
    emit: (message) => deadlineOutput.push(message),
  });
  deadlineRuntime.handleMessage(startMessage());
  deadlineClock.advance(PAYLOAD_ANALYSIS_DEADLINE_MS);
  assert.equal(deadlineOutput.at(-1).code, "deadline");
  assert.equal(deadlineRuntime.resourceSnapshot().activeTimer, 0);
});

test("Worker protocol ignores stale generations and cancel releases every active resource", () => {
  const clock = new FakeClock();
  const output = [];
  const runtime = createPayloadAnalysisWorkerProtocolRuntime({
    now: clock.now,
    timer: clock.timer,
    emit: (message) => output.push(message),
  });
  runtime.handleMessage(startMessage({ generation: 2 }));
  runtime.handleMessage({
    protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
    type: "chunk",
    actionId: "action-1",
    generation: 1,
    streamId: "stage-1",
    sequence: 0,
    applicationByteOffset: 0,
    chunk: new ArrayBuffer(1),
  });
  assert.equal(output.length, 0);
  runtime.handleMessage({
    protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
    type: "cancel",
    actionId: "action-1",
    generation: 2,
    reason: "user",
  });
  assert.equal(output.at(-1).type, "cancelled");
  assert.equal(output.at(-1).reason, "user");
  assert.equal(clock.timers.size, 0);
  assert.equal(runtime.resourceSnapshot().activeAction, 0);
});

test("Worker output validation rejects raw bytes in result messages", () => {
  const identity = { actionId: "action", generation: 1 };
  assert.equal(
    isPayloadAnalysisWorkerOutputMessage({
      ...resultMessage(identity, "inspect", "safe"),
      result: { kind: "unsafe", body: new ArrayBuffer(1) },
    }),
    false,
  );
  assert.equal(
    isPayloadAnalysisWorkerOutputMessage(
      resultMessage(identity, "inspect", "safe"),
    ),
    true,
  );
  assert.equal(
    isPayloadAnalysisWorkerInputMessage({
      ...startMessage(),
      Authorization: "Bearer must-not-cross",
    }),
    false,
  );
});

test("client returns unsupported before creating a Worker, reader, timer, or controller", async () => {
  for (const reason of [
    "module-worker-unavailable",
    "fetch-stream-unavailable",
    "abort-controller-unavailable",
    "fatal-text-decoder-unavailable",
    "transferable-array-buffer-unavailable",
  ]) {
    const clock = new FakeClock();
    let workers = 0;
    let reads = 0;
    const client = createPayloadAnalysisWorkerClient({
      now: clock.now,
      timer: clock.timer,
      capabilities: () => ({ supported: false, reason }),
      createWorker: () => {
        workers += 1;
        return new ProtocolWorker(clock);
      },
      readArtifact: async () => {
        reads += 1;
        throw new Error("must not read");
      },
    });
    const outcome = await client.runAction({
      requestId: REQUEST_ID,
      parameters: parameters("inspect"),
      streams: [stream()],
    });
    assert.equal(outcome.status, "unsupported");
    assert.equal(outcome.unsupportedReason, reason);
    assert.equal(workers, 0);
    assert.equal(reads, 0);
    assert.equal(clock.timers.size, 0);
    assert.deepEqual(client.resourceSnapshot(), {
      activeReader: 0,
      activeWorker: 0,
      activeTimer: 0,
      activeController: 0,
      queuedChunks: 0,
      retainedResults: 0,
    });
  }
});

test("client transfers exclusive chunks, verifies sequential streams, and releases resources", async () => {
  const clock = new FakeClock();
  const workers = [];
  const detached = [];
  let readNumber = 0;
  const client = createPayloadAnalysisWorkerClient({
    now: clock.now,
    timer: clock.timer,
    capabilities: supportedCapabilities,
    createWorker: () => {
      const worker = new ProtocolWorker(clock);
      workers.push(worker);
      return worker;
    },
    readArtifact: async (options) => {
      readNumber += 1;
      return chunkReader(readNumber === 1 ? [2, 1] : [4], detached)(options);
    },
  });
  const outcome = await client.runAction({
    requestId: REQUEST_ID,
    parameters: { ...parameters("search"), scope: "all" },
    streams: [
      stream("first", 3),
      stream("second", 4, "UPSTREAM_REQUEST"),
    ],
  });

  assert.equal(outcome.status, "completed");
  assert.equal(outcome.result.completion, "complete");
  assert.equal(outcome.result.result.kind, "text-search");
  assert.equal(outcome.applicationBytesRead, 7);
  assert.deepEqual(outcome.verifiedStreamIds, ["first", "second"]);
  assert.deepEqual(detached, [0, 0, 0]);
  assert.deepEqual(
    workers[0].sent.filter((message) => message.type === "chunk").map((message) => message.chunkBytes),
    [2, 1, 4],
  );
  assert.equal(workers[0].terminated, true);
  assert.equal(clock.timers.size, 0);
  assert.deepEqual(client.resourceSnapshot(), {
    activeReader: 0,
    activeWorker: 0,
    activeTimer: 0,
    activeController: 0,
    queuedChunks: 0,
    retainedResults: 1,
  });
  client.clearResult("search");
  assert.equal(client.resourceSnapshot().retainedResults, 0);
});

test("client waits for each Worker acknowledgment before reading another chunk", async () => {
  const clock = new FakeClock();
  const worker = new ControlledAckWorker(clock, (identity, mode) =>
    resultMessage(identity, mode, "bounded-in-flight"),
  );
  const client = createPayloadAnalysisWorkerClient({
    now: clock.now,
    timer: clock.timer,
    capabilities: supportedCapabilities,
    createWorker: () => worker,
    readArtifact: chunkReader([1, 1]),
  });

  const pending = client.runAction({
    requestId: REQUEST_ID,
    parameters: parameters("inspect"),
    streams: [stream("bounded", 2)],
  });
  assert.equal(
    worker.sent.filter((message) => message.type === "chunk").length,
    1,
  );
  assert.equal(client.resourceSnapshot().queuedChunks, 1);

  worker.acknowledgeNextChunk();
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(
    worker.sent.filter((message) => message.type === "chunk").length,
    2,
  );
  assert.equal(client.resourceSnapshot().queuedChunks, 1);

  worker.acknowledgeNextChunk();
  const outcome = await pending;
  assert.equal(outcome.status, "completed");
  assert.equal(outcome.applicationBytesRead, 2);
  assert.equal(client.resourceSnapshot().queuedChunks, 0);
});

test("new action, user cancel, and stale Worker messages cannot contaminate the current generation", async () => {
  const clock = new FakeClock();
  const workers = [];
  let readCall = 0;
  const client = createPayloadAnalysisWorkerClient({
    now: clock.now,
    timer: clock.timer,
    capabilities: supportedCapabilities,
    createWorker: () => {
      const worker = new ProtocolWorker(clock);
      workers.push(worker);
      return worker;
    },
    readArtifact: (options) => {
      readCall += 1;
      if (readCall > 1) return chunkReader([1])(options);
      return new Promise((resolve) => {
        options.signal.addEventListener(
          "abort",
          () =>
            resolve({
              completion: "cancelled",
              applicationBytesRead: 0,
              expectedApplicationBytes: options.expectedApplicationBytes,
              readVerified: false,
              metadataRefreshRequired: false,
              headers: headers(),
            }),
          { once: true },
        );
      });
    },
  });
  const first = client.runAction({
    requestId: `${REQUEST_ID}-first`,
    parameters: parameters("inspect"),
    streams: [stream("first", 1)],
  });
  const second = client.runAction({
    requestId: `${REQUEST_ID}-second`,
    parameters: parameters("inspect"),
    streams: [stream("second", 1)],
  });
  assert.equal((await first).status, "cancelled");
  assert.equal((await first).cancelReason, "superseded");
  const secondOutcome = await second;
  assert.equal(secondOutcome.status, "completed");
  assert.equal(workers[0].terminated, true);
  workers[0].emit(
    resultMessage(
      { actionId: "payload-action-1-1", generation: 1 },
      "inspect",
      "stale",
    ),
  );
  assert.equal(client.getResult("inspect"), null);

  const pending = client.runAction({
    requestId: `${REQUEST_ID}-third`,
    parameters: parameters("search"),
    streams: [stream("third", 1)],
  });
  client.cancel("user");
  const cancelled = await pending;
  assert.equal(cancelled.status, "cancelled");
  assert.equal(cancelled.cancelReason, "user");
  assert.equal(client.resourceSnapshot().activeWorker, 0);
});

test("deadline starts at click and preserves completed read verification when analysis is unfinished", async () => {
  const clock = new FakeClock();
  const client = createPayloadAnalysisWorkerClient({
    now: clock.now,
    timer: clock.timer,
    capabilities: supportedCapabilities,
    createWorker: () => new ResultWorker(clock, null),
    readArtifact: chunkReader([1]),
  });
  const pending = client.runAction({
    requestId: REQUEST_ID,
    parameters: parameters("inspect"),
    streams: [stream("verified-before-timeout", 1)],
  });
  for (let flush = 0; flush < 4; flush += 1) await Promise.resolve();
  assert.equal(client.resourceSnapshot().activeReader, 0);
  clock.advance(PAYLOAD_ANALYSIS_DEADLINE_MS);
  const outcome = await pending;
  assert.equal(outcome.status, "deadline");
  assert.equal(outcome.startedAtMonotonicMs, 1_000);
  assert.deepEqual(outcome.verifiedStreamIds, ["verified-before-timeout"]);
  assert.equal(client.resourceSnapshot().activeTimer, 0);
});

test("client enforces one aggregate byte cap across streams and keeps no raw input", async () => {
  const clock = new FakeClock();
  const worker = new ProtocolWorker(clock);
  let readCall = 0;
  const client = createPayloadAnalysisWorkerClient({
    now: clock.now,
    timer: clock.timer,
    capabilities: supportedCapabilities,
    createWorker: () => worker,
    readArtifact: (options) => {
      readCall += 1;
      return chunkReader(readCall === 1 ? [2] : [1])(options);
    },
    limits: { maxApplicationBytes: 2 },
  });
  const outcome = await client.runAction({
    requestId: REQUEST_ID,
    parameters: { ...parameters("search"), scope: "all" },
    streams: [
      stream("budget-first", 2),
      stream("budget-second", 1, "UPSTREAM_REQUEST"),
    ],
  });
  assert.equal(outcome.status, "resource-stop");
  assert.equal(outcome.stopReason, "byte-cap");
  assert.equal(outcome.applicationBytesRead, 2);
  assert.deepEqual(outcome.verifiedStreamIds, ["budget-first"]);
  assert.equal(worker.terminated, true);
  assert.equal(client.resourceSnapshot().queuedChunks, 0);
  assert.equal(client.resourceSnapshot().activeController, 0);
});

test("each mode retains at most one bounded result and clear/dispose releases every slot", async () => {
  const clock = new FakeClock();
  let marker = 0;
  const client = createPayloadAnalysisWorkerClient({
    now: clock.now,
    timer: clock.timer,
    capabilities: supportedCapabilities,
    createWorker: () =>
      new ResultWorker(clock, (identity, mode) =>
        resultMessage(
          identity,
          mode,
          ++marker,
          mode === "search" ? "truncated" : "complete",
        ),
      ),
    readArtifact: chunkReader([1]),
  });
  for (const mode of ["inspect", "compare", "search", "events"]) {
    const outcome = await client.runAction({
      requestId: REQUEST_ID,
      parameters: parameters(mode, String(marker)),
      streams: [stream(`${mode}-stream`, 1)],
    });
    assert.equal(outcome.status, "completed");
  }
  assert.equal(client.resourceSnapshot().retainedResults, 4);
  const firstInspectMarker = client.getResult("inspect").message.result.marker;
  await client.runAction({
    requestId: REQUEST_ID,
    parameters: parameters("inspect", "replacement"),
    streams: [stream("inspect-replacement", 1)],
  });
  assert.notEqual(
    client.getResult("inspect").message.result.marker,
    firstInspectMarker,
  );
  assert.equal(client.resourceSnapshot().retainedResults, 4);
  assert.equal(client.getResult("search").message.completion, "truncated");
  client.clearResult("compare");
  assert.equal(client.resourceSnapshot().retainedResults, 3);
  client.dispose();
  assert.equal(client.resourceSnapshot().retainedResults, 0);
});

test("transport and Worker failures have deterministic outcomes and release all active resources", async () => {
  for (const [failure, expectedKind, refresh] of [
    ["transport", "transport", true],
    ["worker", "worker", false],
  ]) {
    const clock = new FakeClock();
    let worker;
    const client = createPayloadAnalysisWorkerClient({
      now: clock.now,
      timer: clock.timer,
      capabilities: supportedCapabilities,
      createWorker: () => {
        worker = new ResultWorker(clock, null);
        return worker;
      },
      readArtifact:
        failure === "transport"
          ? async () => {
              throw {
                kind: "preflight",
                code: 1304,
                metadataRefreshRequired: true,
              };
            }
          : (options) =>
              new Promise((resolve) => {
                queueMicrotask(() => worker.emitError());
                options.signal.addEventListener(
                  "abort",
                  () =>
                    resolve({
                      completion: "cancelled",
                      applicationBytesRead: 0,
                      expectedApplicationBytes:
                        options.expectedApplicationBytes,
                      readVerified: false,
                      metadataRefreshRequired: false,
                      headers: headers(),
                    }),
                  { once: true },
                );
              }),
    });
    const outcome = await client.runAction({
      requestId: REQUEST_ID,
      parameters: parameters("inspect"),
      streams: [stream()],
    });
    assert.equal(outcome.status, "error");
    assert.equal(outcome.errorKind, expectedKind);
    assert.equal(outcome.metadataRefreshRequired, refresh);
    assert.equal(
      outcome.transportErrorKind,
      failure === "transport" ? "preflight" : null,
    );
    assert.equal(
      outcome.transportErrorCode,
      failure === "transport" ? 1304 : null,
    );
    assert.equal(worker.terminated, true);
    assert.equal(clock.timers.size, 0);
    assert.equal(client.resourceSnapshot().activeController, 0);
  }
});
