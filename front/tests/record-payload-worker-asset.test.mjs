import test from "node:test";
import assert from "node:assert/strict";

import {
  createRequestPayloadAnalysisWorker,
  REQUEST_PAYLOAD_ANALYSIS_WORKER_NAME,
} from "../src/pages/record/payload-analysis/workerAsset.ts";

test("Record Payload Worker factory creates a same-origin module Worker without credentials", () => {
  const OriginalWorker = globalThis.Worker;
  const created = [];
  class FakeWorker {
    constructor(url, options) {
      created.push({ url, options });
    }
  }
  globalThis.Worker = FakeWorker;
  try {
    createRequestPayloadAnalysisWorker();
  } finally {
    if (OriginalWorker === undefined) delete globalThis.Worker;
    else globalThis.Worker = OriginalWorker;
  }

  assert.equal(created.length, 1);
  assert.equal(created[0].url.protocol, "file:");
  assert.match(
    created[0].url.pathname,
    /\/src\/workers\/requestPayloadAnalysis\.worker\.ts$/,
  );
  assert.deepEqual(created[0].options, {
    type: "module",
    name: REQUEST_PAYLOAD_ANALYSIS_WORKER_NAME,
  });
  assert.doesNotMatch(JSON.stringify(created[0]), /authorization|cookie|token/i);
});
