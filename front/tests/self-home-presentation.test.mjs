import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { knownTokenTotal, selfBaseUrls, selfTrendSeries, tokenEvidenceIncomplete, walletText } from "../src/pages/account-home/homePresentation.ts";

const totals = (requestCount, input, output, wallet, currency = "USD") => ({
  request_count: requestCount, success_count: requestCount, error_count: 0, cancelled_count: 0,
  input_tokens_known: input, input_tokens_unknown_samples: 0,
  output_tokens_known: output, output_tokens_unknown_samples: 0,
  wallet_currency: currency, wallet_debit_known: wallet,
  wallet_debit_state: wallet === null ? "UNKNOWN" : "KNOWN_LOWER_BOUND",
  wallet_debit_unknown_count: 0,
});

test("Base URLs prefer configured browser origin and keep Responses on OpenAI root", () => {
  assert.deepEqual(selfBaseUrls("https://gateway.example.test/app", "http://localhost:29528"), [
    { kind: "aggregate", url: "https://gateway.example.test/ai" },
    { kind: "openai", url: "https://gateway.example.test/ai/openai" },
    { kind: "anthropic", url: "https://gateway.example.test/ai/anthropic" },
    { kind: "gemini", url: "https://gateway.example.test/ai/gemini" },
  ]);
  assert.equal(selfBaseUrls(null, "http://localhost:29528")[0].url, "http://localhost:29528/ai");
  assert.equal(selfBaseUrls("javascript:alert(1)", "http://localhost:29528")[0].url, "http://localhost:29528/ai");
  assert.equal(selfBaseUrls(null, "invalid").length, 0);
});

test("home presentation keeps unknown distinct from zero and formats only one wallet currency", () => {
  const unknown = totals(1, null, null, null);
  assert.equal(knownTokenTotal(unknown), null);
  assert.equal(walletText(unknown), null);
  assert.equal(tokenEvidenceIncomplete(unknown), true);
  const known = totals(1, "9007199254740993", "7", "0.000000000001", "CNY");
  assert.equal(knownTokenTotal(known), "9007199254741000");
  assert.equal(walletText(known), "CNY 0.000000000001");
});

test("five-minute trend follows the returned today window and hides rebuild zeroes", () => {
  const a = totals(0, null, null, null);
  const b = totals(1, "2", "3", "0.5");
  const page = {
    projection: { mode: "READY" },
    today_start_ms: 86_400_000,
    today_end_ms: 87_000_000,
    trend: [
      { start_ms: 86_400_000, end_ms: 86_700_000, totals: a },
      { start_ms: 86_700_000, end_ms: 87_000_000, totals: b },
    ],
  };
  assert.deepEqual(selfTrendSeries(page, "REQUESTS"), [0, 1]);
  assert.deepEqual(selfTrendSeries(page, "TOKENS"), [null, 5]);
  assert.deepEqual(selfTrendSeries(page, "WALLET"), [null, 0.5]);
  assert.deepEqual(selfTrendSeries({ ...page, projection: { mode: "BUILDING" } }, "REQUESTS"), [null, null]);
});

test("personal home service and dev proxy stay under current routes", async () => {
  const [service, vite] = await Promise.all([
    readFile(new URL("../src/services/selfHome.ts", import.meta.url), "utf8"),
    readFile(new URL("../vite.config.ts", import.meta.url), "utf8"),
  ]);
  assert.match(service, /\/api\/me\/overview/);
  assert.match(service, /\/api\/me\/statistics\/home/);
  assert.doesNotMatch(service, /\/api\/admin/);
  assert.match(vite, /'\/ai':\s*\{\s*target: 'http:\/\/localhost:29527'/);
  assert.doesNotMatch(vite, /rewrite:|\/ai\/responses/);
});

test("account switching clears home data and discards an old request", async () => {
  const [page, app] = await Promise.all([
    readFile(new URL("../src/pages/account-home/SelfHomePage.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/App.vue", import.meta.url), "utf8"),
  ]);
  assert.match(page, /onAccountScopeChange\(\(\) => \{\s*stopPoll\(\);\s*overview\.value = null;\s*statistics\.value = null;/);
  assert.match(page, /current\.signal\.aborted \|\| controller !== current/);
  assert.match(page, /document\.visibilityState !== "visible"/);
  assert.match(app, /:key="accountGeneration"/);
});
