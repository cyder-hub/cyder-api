import test from "node:test";
import assert from "node:assert/strict";

import {
  artifactEvidenceIdentity,
  artifactEvidenceIdentityKey,
  buildPayloadAnalysisAction,
  useRecordPayloadAnalysis,
} from "../src/pages/record/composables/useRecordPayloadAnalysis.ts";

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
  content_sha256: `${kind}-content`,
  object_sha256: `${kind}-object`,
  storage_backend: "LOCAL",
  object_state: "PRESENT",
  captured_at: 1_700_000_000_000,
  object_state_updated_at: 1_700_000_000_000,
  last_verified_at: null,
  ...overrides,
});

const metadata = (requestId, artifacts, overrides = {}) => ({
  artifact_schema_version: 4,
  request_id: requestId,
  actual_response_mode: "NON_STREAMING",
  downstream_http_status: 200,
  artifacts,
  ...overrides,
});

const record = (downstream = "OPENAI", upstream = "ANTHROPIC") => ({
  request: { downstream_protocol: downstream },
  target: upstream ? { source: { upstream_protocol: upstream } } : null,
});

const buildInput = (overrides = {}) => ({
  requestId: "request-a",
  mode: "inspect",
  stage: "downstream_request",
  metadata: metadata("request-a", [artifact("DOWNSTREAM_REQUEST")]),
  record: record(),
  search: { scope: "stage", literal: "needle", caseMode: "exact" },
  events: {
    direction: "upstream",
    dispatch: "all",
    event: "",
    id: "",
    data: "",
  },
  ...overrides,
});

const resultMessage = (mode, ordinal) => ({
  protocolVersion: 1,
  type: "result",
  actionId: `action-${ordinal}`,
  generation: ordinal,
  mode,
  completion: "complete",
  stopReason: null,
  result: { kind: `${mode}-result`, ordinal },
  resources: {
    retainedInputBytes: 0,
    retainedNodes: 1,
    retainedResults: 1,
  },
});

const completedOutcome = (action, ordinal) => ({
  requestId: action.requestId,
  mode: action.parameters.mode,
  actionId: `action-${ordinal}`,
  generation: ordinal,
  startedAtMonotonicMs: ordinal,
  finishedAtMonotonicMs: ordinal + 1,
  applicationBytesRead: action.streams.reduce(
    (total, stream) => total + stream.expectedApplicationBytes,
    0,
  ),
  verifiedStreamIds: action.streams.map((stream) => stream.streamId),
  status: "completed",
  result: resultMessage(action.parameters.mode, ordinal),
});

class ImmediateClient {
  actions = [];
  cancellations = [];
  cleared = [];
  disposed = false;

  async runAction(action) {
    this.actions.push(action);
    return completedOutcome(action, this.actions.length);
  }

  cancel(reason) {
    this.cancellations.push(reason);
  }

  clearResult(mode) {
    this.cleared.push(mode);
    return true;
  }

  clearAllResults() {
    this.cleared.push("all");
  }

  dispose() {
    this.disposed = true;
  }
}

const deferred = () => {
  let resolve;
  const promise = new Promise((resolvePromise) => {
    resolve = resolvePromise;
  });
  return { promise, resolve };
};

class SupersedingClient extends ImmediateClient {
  pending = null;

  runAction(action) {
    this.actions.push(action);
    if (this.pending) {
      this.pending.resolve({
        ...completedOutcome(this.pending.action, this.actions.length - 1),
        status: "cancelled",
        cancelReason: "superseded",
        result: undefined,
      });
    }
    const next = deferred();
    this.pending = { ...next, action };
    return next.promise;
  }

  cancel(reason) {
    super.cancel(reason);
    if (!this.pending) return;
    const pending = this.pending;
    this.pending = null;
    pending.resolve({
      ...completedOutcome(pending.action, this.actions.length),
      status: "cancelled",
      cancelReason: reason,
      result: undefined,
    });
  }

  complete() {
    const pending = this.pending;
    this.pending = null;
    pending.resolve(completedOutcome(pending.action, this.actions.length));
  }
}

test("analysis actions honor fixed stage, pair, scope, direction, and wire semantics", () => {
  const allJson = [
    artifact("DOWNSTREAM_REQUEST"),
    artifact("UPSTREAM_REQUEST"),
    artifact("UPSTREAM_RESPONSE"),
    artifact("DOWNSTREAM_RESPONSE"),
  ];
  const inspect = buildPayloadAnalysisAction(
    buildInput({
      stage: "upstream_request",
      metadata: metadata("request-a", allJson),
    }),
  );
  assert.equal(inspect.ok, true);
  assert.deepEqual(inspect.action.streams.map((entry) => entry.artifactKind), [
    "UPSTREAM_REQUEST",
  ]);

  const requestCompare = buildPayloadAnalysisAction(
    buildInput({
      mode: "compare",
      stage: "downstream_request",
      metadata: metadata("request-a", allJson),
    }),
  );
  assert.equal(requestCompare.ok, true);
  assert.equal(requestCompare.action.parameters.pair, "request");
  assert.equal(requestCompare.action.parameters.sameWire, false);
  assert.equal(requestCompare.action.parameters.leftWireFamily, "OPENAI");
  assert.equal(requestCompare.action.parameters.rightWireFamily, "ANTHROPIC");

  const responseCompare = buildPayloadAnalysisAction(
    buildInput({
      mode: "compare",
      stage: "downstream_response",
      metadata: metadata("request-a", allJson, {
        actual_response_mode: "STREAMING",
      }),
      record: record("OPENAI", "OPENAI"),
    }),
  );
  assert.equal(responseCompare.ok, true);
  assert.equal(responseCompare.action.parameters.pair, "response");
  assert.equal(responseCompare.action.parameters.sameWire, true);
  assert.equal(responseCompare.action.parameters.streamingResponse, true);

  const search = buildPayloadAnalysisAction(
    buildInput({
      mode: "search",
      metadata: metadata("request-a", allJson),
      search: {
        scope: "all",
        literal: "Needle",
        caseMode: "ascii-insensitive",
      },
    }),
  );
  assert.equal(search.ok, true);
  assert.equal(search.action.parameters.scope, "all");
  assert.deepEqual(
    search.action.streams.map((entry) => entry.artifactKind),
    [
      "DOWNSTREAM_REQUEST",
      "UPSTREAM_REQUEST",
      "UPSTREAM_RESPONSE",
      "DOWNSTREAM_RESPONSE",
    ],
  );

  const events = buildPayloadAnalysisAction(
    buildInput({
      mode: "events",
      metadata: metadata(
        "request-a",
        [
          artifact("UPSTREAM_RESPONSE", { content_type: "TEXT" }),
          artifact("DOWNSTREAM_RESPONSE", { content_type: "TEXT" }),
        ],
        { actual_response_mode: "STREAMING" },
      ),
      events: {
        direction: "both",
        dispatch: "dispatched",
        event: "message",
        id: "7",
        data: "delta",
      },
    }),
  );
  assert.equal(events.ok, true);
  assert.equal(events.action.parameters.direction, "both");
  assert.deepEqual(events.action.streams.map((entry) => entry.artifactKind), [
    "UPSTREAM_RESPONSE",
    "DOWNSTREAM_RESPONSE",
  ]);

  assert.deepEqual(
    buildPayloadAnalysisAction(
      buildInput({ mode: "compare", record: record("OPENAI", null) }),
    ),
    { ok: false, reason: "upstream-wire-unavailable" },
  );
});

test("evidence identity ignores verification time but invalidates on storage evidence changes and CORRUPT", async () => {
  const client = new ImmediateClient();
  let refreshes = 0;
  const state = useRecordPayloadAnalysis({
    createClient: () => client,
    refreshMetadata: async () => {
      refreshes += 1;
    },
  });
  const initialArtifact = artifact("DOWNSTREAM_REQUEST");
  const initialMetadata = metadata("request-a", [initialArtifact]);
  state.beginRequest("request-a");
  await state.run({
    mode: "inspect",
    stage: "downstream_request",
    metadata: initialMetadata,
    record: record(),
  });
  assert.ok(state.results.inspect.value);
  assert.equal(refreshes, 1);

  const before = artifactEvidenceIdentity(initialArtifact);
  const verificationOnly = artifact("DOWNSTREAM_REQUEST", {
    last_verified_at: 1_700_000_010_000,
  });
  assert.equal(
    artifactEvidenceIdentityKey(before),
    artifactEvidenceIdentityKey(artifactEvidenceIdentity(verificationOnly)),
  );
  state.reconcileMetadata(metadata("request-a", [verificationOnly]));
  assert.ok(state.results.inspect.value);

  state.reconcileMetadata(
    metadata("request-a", [
      artifact("DOWNSTREAM_REQUEST", {
        object_state: "CORRUPT",
        object_state_updated_at: 1_700_000_020_000,
      }),
    ]),
  );
  assert.equal(state.results.inspect.value, null);
});

test("new actions supersede active work while tab exit preserves completed slots", async () => {
  const client = new SupersedingClient();
  const state = useRecordPayloadAnalysis({ createClient: () => client });
  const input = {
    mode: "inspect",
    stage: "downstream_request",
    metadata: metadata("request-a", [artifact("DOWNSTREAM_REQUEST")]),
    record: record(),
  };
  state.beginRequest("request-a");
  const first = state.run(input);
  const second = state.run(input);
  const firstOutcome = await first;
  assert.equal(firstOutcome.status, "cancelled");
  assert.equal(firstOutcome.cancelReason, "superseded");
  assert.equal(state.active.value.mode, "inspect");
  client.complete();
  await second;
  assert.ok(state.results.inspect.value);

  state.cancel("tab-exit");
  assert.ok(state.results.inspect.value);
  assert.equal(client.cancellations.at(-1), "tab-exit");
});

test("displayed result slots match the selected stage and current action inputs", async () => {
  const client = new ImmediateClient();
  const state = useRecordPayloadAnalysis({ createClient: () => client });
  const allJson = [
    artifact("DOWNSTREAM_REQUEST"),
    artifact("UPSTREAM_REQUEST"),
    artifact("UPSTREAM_RESPONSE"),
    artifact("DOWNSTREAM_RESPONSE"),
  ];
  const current = {
    metadata: metadata("request-a", allJson),
    record: record(),
  };
  state.beginRequest("request-a");

  await state.run({
    ...current,
    mode: "inspect",
    stage: "downstream_request",
  });
  assert.ok(
    state.resultFor({
      ...current,
      mode: "inspect",
      stage: "downstream_request",
    }),
  );
  assert.equal(
    state.resultFor({
      ...current,
      mode: "inspect",
      stage: "upstream_request",
    }),
    null,
  );

  state.inputs.searchScope = "stage";
  state.inputs.searchLiteral = "needle";
  await state.run({
    ...current,
    mode: "search",
    stage: "downstream_request",
  });
  assert.ok(
    state.resultFor({
      ...current,
      mode: "search",
      stage: "downstream_request",
    }),
  );
  state.inputs.searchLiteral = "different";
  assert.equal(
    state.resultFor({
      ...current,
      mode: "search",
      stage: "downstream_request",
    }),
    null,
  );
  state.inputs.searchLiteral = "needle";
  assert.ok(
    state.resultFor({
      ...current,
      mode: "search",
      stage: "downstream_request",
    }),
  );

  const eventContext = {
    metadata: metadata(
      "request-a",
      [artifact("UPSTREAM_RESPONSE", { content_type: "TEXT" })],
      { actual_response_mode: "STREAMING" },
    ),
    record: record(),
    mode: "events",
    stage: "upstream_response",
  };
  state.inputs.eventDirection = "upstream";
  state.inputs.eventData = "delta";
  await state.run(eventContext);
  assert.ok(state.resultFor(eventContext));
  state.inputs.eventData = "replacement";
  assert.equal(state.resultFor(eventContext), null);

  await state.run({
    ...current,
    mode: "inspect",
    stage: "downstream_request",
    metadata: null,
  });
  assert.equal(state.buildError.value, "metadata-unavailable");
  assert.ok(state.lastOutcome.value);
  state.clearTransientStatus();
  assert.equal(state.buildError.value, null);
  assert.equal(state.lastOutcome.value, null);
  assert.ok(state.results.inspect.value);
});

test("rerun rereads artifacts, keeps at most one result per mode, and reset clears ephemeral state", async () => {
  const client = new ImmediateClient();
  const state = useRecordPayloadAnalysis({ createClient: () => client });
  const jsonArtifacts = [
    artifact("DOWNSTREAM_REQUEST"),
    artifact("UPSTREAM_REQUEST"),
    artifact("UPSTREAM_RESPONSE"),
    artifact("DOWNSTREAM_RESPONSE"),
  ];
  const common = {
    stage: "downstream_request",
    metadata: metadata("request-a", jsonArtifacts),
    record: record(),
  };
  state.beginRequest("request-a");
  await state.run({ ...common, mode: "inspect" });
  await state.run({ ...common, mode: "inspect" });
  assert.equal(client.actions.length, 2);
  assert.equal(state.results.inspect.value.result.result.ordinal, 2);

  await state.run({ ...common, mode: "compare" });
  state.inputs.searchScope = "all";
  state.inputs.searchLiteral = "needle";
  await state.run({ ...common, mode: "search" });
  state.inputs.eventDirection = "both";
  state.inputs.event = "message";
  await state.run({
    ...common,
    mode: "events",
    metadata: metadata(
      "request-a",
      [
        artifact("UPSTREAM_RESPONSE", { content_type: "TEXT" }),
        artifact("DOWNSTREAM_RESPONSE", { content_type: "TEXT" }),
      ],
      { actual_response_mode: "STREAMING" },
    ),
  });
  assert.equal(
    Object.values(state.results).filter((slot) => slot.value !== null).length,
    4,
  );

  state.reset("auth-revoked");
  assert.equal(state.activeRequestId.value, "");
  assert.equal(state.inputs.searchLiteral, "");
  assert.equal(state.inputs.event, "");
  assert.equal(
    Object.values(state.results).filter((slot) => slot.value !== null).length,
    0,
  );
  assert.equal(client.cancellations.at(-1), "auth-revoked");

  state.beginRequest("request-b");
  assert.equal(state.activeRequestId.value, "request-b");
  state.reset("drawer-close");
  assert.equal(client.cancellations.at(-1), "drawer-close");
});
