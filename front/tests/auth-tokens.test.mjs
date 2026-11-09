import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  clearAccessToken,
  getAccessToken,
  setAccessToken,
} from "../src/services/authTokens.ts";

const ROOT = new URL("../", import.meta.url);

test("manager access token has one process-memory owner", () => {
  clearAccessToken();
  assert.equal(getAccessToken(), null);

  setAccessToken("access-current");
  assert.equal(getAccessToken(), "access-current");

  setAccessToken("access-rotated");
  assert.equal(getAccessToken(), "access-rotated");

  clearAccessToken();
  assert.equal(getAccessToken(), null);
});

test("access token changes never read, write or delete browser storage", () => {
  const scopes = ["localStorage", "sessionStorage"];
  const descriptors = scopes.map((scope) => Object.getOwnPropertyDescriptor(globalThis, scope));
  for (const scope of scopes) Object.defineProperty(globalThis, scope, {
    configurable: true, get() { throw new Error("authentication must not access browser storage"); },
  });
  try {
    setAccessToken("synthetic-memory-only");
    assert.equal(getAccessToken(), "synthetic-memory-only");
    clearAccessToken();
    assert.equal(getAccessToken(), null);
  } finally {
    scopes.forEach((scope, index) => {
      if (descriptors[index]) Object.defineProperty(globalThis, scope, descriptors[index]);
      else delete globalThis[scope];
    });
  }
});

test("runtime auth token module cannot persist or parse token records", async () => {
  const source = await readFile(
    new URL("src/services/authTokens.ts", ROOT),
    "utf8",
  );
  assert.doesNotMatch(source, /localStorage|sessionStorage|setItem|getItem|removeItem|JSON\.parse|revision|refresh_token/);
});
