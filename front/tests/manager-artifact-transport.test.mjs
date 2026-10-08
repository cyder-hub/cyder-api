import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  createProtectedManagerRequestGate,
  createProtectedManagerRequestRecovery,
  ManagerAuthenticationRequiredError,
  MAX_BINARY_MANAGER_ERROR_BYTES,
} from "../src/services/httpAuthRefresh.ts";
import {
  createManagerArtifactTransport,
  ManagerArtifactTransportError,
  MAX_ARTIFACT_TRANSFER_CHUNK_BYTES,
} from "../src/services/managerArtifactTransport.ts";
import { acceptAccountSubject, clearAccountSubject } from "../src/services/accountScope.ts";

const REQUEST_ID = "018f0f55-5555-7555-8555-555555555555";
const ARTIFACT_KIND = "downstream-request";
const FRONT_ROOT = new URL("../", import.meta.url);

function jsonErrorResponse(code, status = 401) {
  return new Response(JSON.stringify({ code, msg: `manager error ${code}` }), {
    status,
    headers: { "Content-Type": "application/json; charset=utf-8" },
  });
}

function authHarness(options = {}) {
  let lifecycle = options.lifecycle ?? "authenticated";
  let token = options.token === undefined ? "access-current" : options.token;
  const calls = { restore: 0, recover: 0, revoke: 0 };
  const dependencies = {
    getLifecycle: () => lifecycle,
    getAccessToken: () => token,
    restoreSession: async () => {
      calls.restore += 1;
      const restored = options.restoreResult ?? true;
      if (restored) {
        lifecycle = "authenticated";
        token = "access-restored";
      }
      return restored;
    },
    recoverAccess: async () => {
      calls.recover += 1;
      if (options.recoveryError) throw options.recoveryError;
      token = options.recoveredToken ?? "access-recovered";
      lifecycle = "authenticated";
      return token;
    },
    revokeSession: () => {
      calls.revoke += 1;
      token = null;
      lifecycle = "anonymous";
    },
  };
  return {
    calls,
    gate: createProtectedManagerRequestGate(dependencies),
    recovery: createProtectedManagerRequestRecovery(dependencies),
    setLifecycle(value, nextToken = token) {
      lifecycle = value;
      token = nextToken;
    },
    get lifecycle() {
      return lifecycle;
    },
  };
}

function transportWith(fetchImplementation, auth = authHarness()) {
  return {
    auth,
    transport: createManagerArtifactTransport({
      fetch: fetchImplementation,
      gateProtectedRequest: auth.gate,
      recoverProtectedRequest: auth.recovery,
    }),
  };
}

async function readAll(transport, expectedApplicationBytes, options = {}) {
  const chunks = [];
  const controller = options.controller ?? new AbortController();
  const result = await transport.readArtifact({
    requestId: REQUEST_ID,
    artifactKind: ARTIFACT_KIND,
    expectedApplicationBytes,
    signal: controller.signal,
    onChunk: async (chunk, progress) => {
      chunks.push({ bytes: new Uint8Array(chunk), progress });
      return options.onChunk?.(chunk, progress);
    },
  });
  return { result, chunks };
}

test("Artifact Fetch gate restores unknown/restoring sessions and blocks anonymous or tokenless requests", async () => {
  for (const lifecycle of ["unknown", "restoring"]) {
    const requests = [];
    const auth = authHarness({ lifecycle, token: null });
    const { transport } = transportWith(async (url, init) => {
      requests.push({ url, init });
      return new Response(null, { status: 200 });
    }, auth);
    const { result } = await readAll(transport, 0);
    assert.equal(result.completion, "verified");
    assert.equal(auth.calls.restore, 1);
    assert.equal(requests[0].init.headers.Authorization, "Bearer access-restored");
  }

  for (const options of [
    { lifecycle: "anonymous", token: null },
    { lifecycle: "authenticated", token: null },
    { lifecycle: "unknown", token: null, restoreResult: false },
  ]) {
    let fetchCalls = 0;
    const auth = authHarness(options);
    const { transport } = transportWith(async () => {
      fetchCalls += 1;
      return new Response(null, { status: 200 });
    }, auth);
    await assert.rejects(
      readAll(transport, 0),
      ManagerAuthenticationRequiredError,
    );
    assert.equal(fetchCalls, 0);
  }
});

test("Artifact Fetch performs one selective pre-body 401 recovery with the shared auth primitive", async () => {
  const requests = [];
  const { auth, transport } = transportWith(async (url, init) => {
    requests.push({ url, init: { ...init, headers: { ...init.headers } } });
    return requests.length === 1
      ? jsonErrorResponse(1432)
      : new Response(new Uint8Array([1, 2, 3]), { status: 200 });
  });

  const { result } = await readAll(transport, 3);
  assert.equal(result.completion, "verified");
  assert.equal(auth.calls.recover, 1);
  assert.equal(requests.length, 2);
  assert.equal(requests[0].init.headers.Authorization, "Bearer access-current");
  assert.equal(requests[1].init.headers.Authorization, "Bearer access-recovered");
  assert.equal(requests[0].init.headers.Range, undefined);
  assert.equal(requests[0].init.headers["Accept-Encoding"], undefined);
  assert.equal(requests[0].init.credentials, "same-origin");
});

test("concurrent Artifact 401 responses share one access recovery flight", async () => {
  let resolveRecovery;
  let recoverCalls = 0;
  const recovery = new Promise((resolve) => {
    resolveRecovery = resolve;
  });
  const auth = authHarness();
  auth.recovery = createProtectedManagerRequestRecovery({
    recoverAccess: async () => {
      recoverCalls += 1;
      return recovery;
    },
    revokeSession: () => {},
  });
  const attempts = new Map();
  const transport = createManagerArtifactTransport({
    fetch: async (url) => {
      const count = (attempts.get(url) ?? 0) + 1;
      attempts.set(url, count);
      return count === 1
        ? jsonErrorResponse(1433)
        : new Response(null, { status: 200 });
    },
    gateProtectedRequest: auth.gate,
    recoverProtectedRequest: auth.recovery,
  });
  const first = transport.readArtifact({
    requestId: `${REQUEST_ID}-a`,
    artifactKind: ARTIFACT_KIND,
    expectedApplicationBytes: 0,
    signal: new AbortController().signal,
    onChunk: () => {},
  });
  const second = transport.readArtifact({
    requestId: `${REQUEST_ID}-b`,
    artifactKind: ARTIFACT_KIND,
    expectedApplicationBytes: 0,
    signal: new AbortController().signal,
    onChunk: () => {},
  });
  await Promise.resolve();
  resolveRecovery("access-shared");
  const results = await Promise.all([first, second]);
  assert.equal(recoverCalls, 1);
  assert.equal(results.every((result) => result.completion === "verified"), true);
  assert.equal([...attempts.values()].every((count) => count === 2), true);
});

test("non-recoverable and second 401 responses become bounded typed preflight errors", async () => {
  for (const responses of [
    [jsonErrorResponse(1303, 409)],
    [jsonErrorResponse(1411, 403)],
    [jsonErrorResponse(1435), jsonErrorResponse(1435)],
  ]) {
    const auth = authHarness();
    const queue = [...responses];
    const { transport } = transportWith(async () => queue.shift(), auth);
    await assert.rejects(
      readAll(transport, 1),
      (error) => {
        assert.ok(error instanceof ManagerArtifactTransportError);
        assert.equal(error.kind, "preflight");
        assert.equal(error.code, responses.at(-1).status === 409 ? 1303 : responses.length === 2 ? 1435 : 1411);
        assert.equal(error.metadataRefreshRequired, false);
        return true;
      },
    );
    assert.equal(auth.calls.recover, responses.length === 2 ? 1 : 0);
  }

  for (const code of [1303, 1304, 1305, 1306, 1307, 1308, 1309, 1311, 1312]) {
    const status = code === 1312 ? 503 : 409;
    const { transport } = transportWith(async () => jsonErrorResponse(code, status));
    await assert.rejects(readAll(transport, 0), (error) => {
      assert.equal(error.kind, "preflight");
      assert.equal(error.status, status);
      assert.equal(error.code, code);
      assert.equal(error.serverMessage, `manager error ${code}`);
      return true;
    });
  }
});

test("definitive recovery failure revokes auth while transient recovery failure preserves it", async () => {
  for (const [recoveryCode, expectedLifecycle, expectedRevokes] of [
    [1410, "anonymous", 1],
    [1402, "anonymous", 1],
    [1414, "authenticated", 0],
  ]) {
    const recoveryError = { response: { data: { code: recoveryCode } } };
    const auth = authHarness({ recoveryError });
    const { transport } = transportWith(
      async () => jsonErrorResponse(1432),
      auth,
    );
    await assert.rejects(readAll(transport, 0), (error) => error === recoveryError);
    assert.equal(auth.lifecycle, expectedLifecycle);
    assert.equal(auth.calls.revoke, expectedRevokes);
  }
});

test("application chunks are split at 64 KiB and EOF verification ignores stored Content-Length", async () => {
  const bytes = new Uint8Array(MAX_ARTIFACT_TRANSFER_CHUNK_BYTES * 2 + 17);
  for (let index = 0; index < bytes.length; index += 1) {
    bytes[index] = index % 251;
  }
  const { transport } = transportWith(
    async () =>
      new Response(bytes, {
        status: 200,
        headers: {
          "Content-Length": "7",
          "Content-Type": "application/json",
          "Content-Encoding": "gzip",
        },
      }),
  );
  const { result, chunks } = await readAll(transport, bytes.byteLength);

  assert.deepEqual(
    chunks.map((chunk) => chunk.bytes.byteLength),
    [MAX_ARTIFACT_TRANSFER_CHUNK_BYTES, MAX_ARTIFACT_TRANSFER_CHUNK_BYTES, 17],
  );
  assert.equal(
    chunks.every(
      (chunk) => chunk.bytes.byteLength <= MAX_ARTIFACT_TRANSFER_CHUNK_BYTES,
    ),
    true,
  );
  assert.deepEqual(
    new Uint8Array(
      chunks.flatMap((chunk) => [...chunk.bytes]),
    ),
    bytes,
  );
  assert.equal(result.applicationBytesRead, bytes.byteLength);
  assert.equal(result.expectedApplicationBytes, bytes.byteLength);
  assert.equal(result.readVerified, true);
  assert.equal(result.metadataRefreshRequired, true);
  assert.equal(result.headers.httpContentEncoding, "gzip");
  assert.equal("contentLength" in result.headers, false);
});

test("zero-byte, controlled stop, and Abort have distinct deterministic read results", async () => {
  const zero = transportWith(async () => new Response(null, { status: 200 }));
  const zeroResult = await readAll(zero.transport, 0);
  assert.equal(zeroResult.result.completion, "verified");
  assert.equal(zeroResult.result.applicationBytesRead, 0);

  let cancellations = 0;
  const controlled = transportWith(
    async () =>
      new Response(
        new ReadableStream({
          start(controller) {
            controller.enqueue(
              new Uint8Array(MAX_ARTIFACT_TRANSFER_CHUNK_BYTES * 2),
            );
          },
          cancel() {
            cancellations += 1;
          },
        }),
        { status: 200 },
      ),
  );
  const stopped = await readAll(
    controlled.transport,
    MAX_ARTIFACT_TRANSFER_CHUNK_BYTES * 2,
    { onChunk: () => ({ type: "stop", reason: "result-cap" }) },
  );
  assert.equal(stopped.result.completion, "controlled-stop");
  assert.equal(stopped.result.stopReason, "result-cap");
  assert.equal(stopped.result.applicationBytesRead, MAX_ARTIFACT_TRANSFER_CHUNK_BYTES);
  assert.equal(stopped.result.readVerified, false);
  assert.equal(cancellations, 1);

  const abortController = new AbortController();
  const aborted = transportWith(
    async () =>
      new Response(
        new Uint8Array(MAX_ARTIFACT_TRANSFER_CHUNK_BYTES * 2),
        { status: 200 },
      ),
  );
  const cancelled = await readAll(
    aborted.transport,
    MAX_ARTIFACT_TRANSFER_CHUNK_BYTES * 2,
    {
      controller: abortController,
      onChunk: () => abortController.abort(),
    },
  );
  assert.equal(cancelled.result.completion, "cancelled");
  assert.equal(cancelled.result.applicationBytesRead, MAX_ARTIFACT_TRANSFER_CHUNK_BYTES);
  assert.equal(cancelled.result.readVerified, false);
});

test("size mismatch and post-header failures require metadata refresh and never auth-replay", async () => {
  for (const [body, expected] of [
    [new Uint8Array([1, 2]), 3],
    [new Uint8Array([1, 2, 3]), 2],
  ]) {
    const { transport } = transportWith(
      async () => new Response(body, { status: 200 }),
    );
    await assert.rejects(readAll(transport, expected), (error) => {
      assert.equal(error.kind, "size-mismatch");
      assert.equal(error.metadataRefreshRequired, true);
      assert.equal(error.expectedApplicationBytes, expected);
      return true;
    });
  }

  let fetchCalls = 0;
  const auth = authHarness();
  const { transport } = transportWith(async () => {
    fetchCalls += 1;
    let first = true;
    return new Response(
      new ReadableStream({
        pull(controller) {
          if (first) {
            first = false;
            controller.enqueue(new Uint8Array([1]));
          } else {
            controller.error(new Error("storage stream interrupted"));
          }
        },
      }),
      { status: 200 },
    );
  }, auth);
  await assert.rejects(readAll(transport, 2), (error) => {
    assert.equal(error.kind, "post-header");
    assert.equal(error.code, null);
    assert.equal(error.metadataRefreshRequired, true);
    assert.equal(error.applicationBytesRead, 1);
    assert.equal(error.expectedApplicationBytes, 2);
    return true;
  });
  assert.equal(fetchCalls, 1);
  assert.equal(auth.calls.recover, 0);
});

test("an account switch cancels artifact delivery after the current chunk", async () => {
  const admin = { user_id: 1, username: "admin", nickname: "Admin", role: "admin", is_enabled: true };
  const other = { user_id: 2, username: "other", nickname: "Other", role: "user", is_enabled: true };
  acceptAccountSubject(admin);
  const delivered = [];
  const { transport } = transportWith(async () => new Response(new Uint8Array([1, 2, 3]), { status: 200 }));
  const result = await transport.readArtifact({
    requestId: REQUEST_ID,
    artifactKind: ARTIFACT_KIND,
    expectedApplicationBytes: 3,
    signal: new AbortController().signal,
    onChunk: async (chunk) => {
      delivered.push(new Uint8Array(chunk));
      acceptAccountSubject(other);
    },
  });
  assert.equal(result.completion, "cancelled");
  assert.equal(delivered.length, 1);
  clearAccountSubject();
});

test("bounded preflight hydration keeps oversized envelopes opaque while HTTP 401 recovers", async () => {
  const auth = authHarness();
  const oversized = new Uint8Array(MAX_BINARY_MANAGER_ERROR_BYTES + 1);
  const transport = createManagerArtifactTransport({
    fetch: async () =>
      new Response(oversized, {
        status: 401,
        headers: { "Content-Type": "application/json" },
      }),
    gateProtectedRequest: auth.gate,
    recoverProtectedRequest: auth.recovery,
  });
  await assert.rejects(readAll(transport, 0), (error) => {
    assert.equal(error.kind, "preflight");
    assert.equal(error.code, null);
    return true;
  });
  assert.equal(auth.calls.recover, 1);
});

test("direct Blob download keeps application bytes and encoded sources without a custom size cap", async () => {
  const bytes = new Uint8Array([0, 255, 1, 254, 2]);
  const requests = [];
  const { auth, transport } = transportWith(async (url, init) => {
    requests.push({ url, init });
    return new Response(bytes, {
      status: 200,
      headers: {
        "Content-Type": "application/octet-stream",
        "Content-Encoding": "gzip",
        "Content-Disposition": 'attachment; filename="artifact.bin"',
        "Content-Length": "1",
      },
    });
  });
  const download = await transport.downloadArtifact({
    requestId: REQUEST_ID,
    artifactKind: ARTIFACT_KIND,
    signal: new AbortController().signal,
  });
  assert.deepEqual(new Uint8Array(await download.blob.arrayBuffer()), bytes);
  assert.equal(download.headers.contentType, "application/octet-stream");
  assert.equal(download.headers.httpContentEncoding, "gzip");
  assert.equal(download.headers.contentDisposition, 'attachment; filename="artifact.bin"');
  assert.equal(requests[0].init.headers.Range, undefined);
  assert.equal("contentLength" in download.headers, false);

  auth.setLifecycle("anonymous", null);
  await assert.rejects(
    transport.downloadArtifact({
      requestId: REQUEST_ID,
      artifactKind: ARTIFACT_KIND,
      signal: new AbortController().signal,
    }),
    ManagerAuthenticationRequiredError,
  );
  assert.equal(requests.length, 1);

  const controller = new AbortController();
  controller.abort();
  let fetchCalls = 0;
  const cancelled = transportWith(async () => {
    fetchCalls += 1;
    return new Response(bytes, { status: 200 });
  });
  await assert.rejects(
    cancelled.transport.downloadArtifact({
      requestId: REQUEST_ID,
      artifactKind: ARTIFACT_KIND,
      signal: controller.signal,
    }),
    (error) => error.kind === "cancelled",
  );
  assert.equal(fetchCalls, 0);
});

test("direct Blob post-header failure is generic and requests metadata refresh", async () => {
  const { transport } = transportWith(async () => ({
    ok: true,
    status: 200,
    headers: new Headers({ "Content-Type": "application/octet-stream" }),
    body: null,
    blob: async () => {
      throw new Error("browser body stream failed");
    },
  }));
  await assert.rejects(
    transport.downloadArtifact({
      requestId: REQUEST_ID,
      artifactKind: ARTIFACT_KIND,
      signal: new AbortController().signal,
    }),
    (error) => {
      assert.equal(error.kind, "post-header");
      assert.equal(error.code, null);
      assert.equal(error.metadataRefreshRequired, true);
      return true;
    },
  );
});

test("network and consumer failures remain distinct from storage integrity failures", async () => {
  const network = transportWith(async () => {
    throw new TypeError("network unavailable");
  });
  await assert.rejects(readAll(network.transport, 0), (error) => {
    assert.equal(error.kind, "network");
    assert.equal(error.metadataRefreshRequired, false);
    return true;
  });

  const consumer = transportWith(
    async () => new Response(new Uint8Array([1]), { status: 200 }),
  );
  await assert.rejects(
    consumer.transport.readArtifact({
      requestId: REQUEST_ID,
      artifactKind: ARTIFACT_KIND,
      expectedApplicationBytes: 1,
      signal: new AbortController().signal,
      onChunk: () => {
        throw new Error("Worker transfer rejected");
      },
    }),
    (error) => {
      assert.equal(error.kind, "consumer");
      assert.equal(error.metadataRefreshRequired, false);
      return true;
    },
  );
});

test("Fetch auth stays in the service boundary and no Worker or component receives credentials", async () => {
  const [transport, runtime, worker, panel] = await Promise.all([
    readFile(
      new URL("src/services/managerArtifactTransport.ts", FRONT_ROOT),
      "utf8",
    ),
    readFile(
      new URL("src/services/managerArtifactRuntime.ts", FRONT_ROOT),
      "utf8",
    ),
    readFile(
      new URL("src/workers/requestPayloadAnalysis.worker.ts", FRONT_ROOT),
      "utf8",
    ),
    readFile(
      new URL(
        "src/pages/record/components/RecordPayloadPanel.vue",
        FRONT_ROOT,
      ),
      "utf8",
    ),
  ]);

  assert.match(runtime, /gateProtectedManagerRequest/);
  assert.match(runtime, /recoverProtectedManagerRequest/);
  assert.match(runtime, /globalThis\.fetch/);
  assert.doesNotMatch(panel, /\bfetch\s*\(/);
  assert.doesNotMatch(
    worker,
    /Authorization|Bearer|Cookie|accessToken|storage_backend|object_sha256|https?:\/\//,
  );
  assert.doesNotMatch(
    transport,
    /localStorage|sessionStorage|indexedDB|\bRange\b|Accept-Encoding|content-length/i,
  );
});
