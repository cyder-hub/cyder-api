import test from "node:test";
import assert from "node:assert/strict";

import { copyText } from "../src/utils/clipboard.ts";
import { createHttpAuthRefreshHandler } from "../src/services/httpAuthRefresh.ts";

test("clipboard helper reports copy success and failure", async () => {
  const originalNavigator = Object.getOwnPropertyDescriptor(globalThis, "navigator");
  const writes = [];
  Object.defineProperty(globalThis, "navigator", {
    configurable: true,
    value: { clipboard: { writeText: async (value) => writes.push(value) } },
  });

  try {
    assert.equal(await copyText("cyder-secret"), true);
    assert.deepEqual(writes, ["cyder-secret"]);
  } finally {
    if (originalNavigator) {
      Object.defineProperty(globalThis, "navigator", originalNavigator);
    } else {
      delete globalThis.navigator;
    }
  }

  assert.equal(await copyText(""), false);
});

test("Create and Rotate opt out of authentication replay", async () => {
  let refreshCalls = 0;
  let retryCalls = 0;
  const error = {
    config: { _skipAuthRetry: true },
    response: { status: 401, data: { code: 1432 } },
  };
  const handler = createHttpAuthRefreshHandler({
    getAccessToken: () => "access-current",
    getLifecycle: () => "authenticated",
    restoreSession: async () => true,
    recoverAccess: async () => {
      refreshCalls += 1;
      throw new Error("not called");
    },
    revokeSession: () => {},
    retryRequest: async () => {
      retryCalls += 1;
    },
  });

  await assert.rejects(handler(error), (caught) => caught === error);
  assert.equal(refreshCalls, 0);
  assert.equal(retryCalls, 0);
});
