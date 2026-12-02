import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { selfBaseUrls } from "../src/pages/account-home/homePresentation.ts";
import { personalCacheRatio, personalSuccessRate, personalTokenValue, personalWalletText } from "../src/pages/personalStatisticsPresentation.ts";

test("Base URLs prefer configured browser origin and keep Responses on OpenAI root", () => {
  assert.deepEqual(selfBaseUrls("https://gateway.example.test/app", "http://localhost:8000"), [
    { kind: "aggregate", url: "https://gateway.example.test/ai" },
    { kind: "openai", url: "https://gateway.example.test/ai/openai" },
    { kind: "anthropic", url: "https://gateway.example.test/ai/anthropic" },
    { kind: "gemini", url: "https://gateway.example.test/ai/gemini" },
  ]);
  assert.equal(selfBaseUrls(null, "http://localhost:8000")[0].url, "http://localhost:8000/ai");
  assert.equal(selfBaseUrls("javascript:alert(1)", "http://localhost:8000")[0].url, "http://localhost:8000/ai");
  assert.equal(selfBaseUrls(null, "invalid").length, 0);
});

test("personal home service and dev proxy stay under current routes", async t => {
  const service = await readFile(new URL("../src/services/selfHome.ts", import.meta.url), "utf8");
  assert.match(service, /\/api\/me\/overview/);
  assert.match(service, /\/api\/me\/statistics\/today/);
  assert.match(service, /\/api\/me\/statistics\/lifetime/);
  assert.doesNotMatch(service, /\/api\/admin/);

  const oldPort = process.env.CYDER_DEV_BACKEND_PORT;
  t.after(() => {
    if (oldPort === undefined) delete process.env.CYDER_DEV_BACKEND_PORT;
    else process.env.CYDER_DEV_BACKEND_PORT = oldPort;
  });
  process.env.CYDER_DEV_BACKEND_PORT = "49123";
  const { default: { server } } = await import("../vite.config.ts?dev-proxy");
  assert.equal(server.strictPort, true);
  for (const route of ["/api", "/ai"]) {
    assert.equal(server.proxy[route].target, "http://127.0.0.1:49123");
    assert.equal(server.proxy[route].rewrite, undefined);
  }
  process.env.CYDER_DEV_BACKEND_PORT = "65536";
  await assert.rejects(import("../vite.config.ts?invalid-port"), /CYDER_DEV_BACKEND_PORT/);
});

test("account switching clears home data and discards an old request", async () => {
  const [page, app] = await Promise.all([
    readFile(new URL("../src/pages/account-home/SelfHomePage.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/App.vue", import.meta.url), "utf8"),
  ]);
  assert.match(page, /onAccountScopeChange\(\(\) => \{ controller\.clear\(\)/);
  assert.match(page, /generation: currentAccountGeneration/);
  assert.match(page, /visible\.value \? state\.value\.overview\.data : null/);
  assert.match(page, /visible\.value \? state\.value\.today\.data : null/);
  assert.match(page, /visible\.value \? state\.value\.lifetime\.data : null/);
  assert.match(page, /document\.visibilityState !== "visible"/);
  assert.match(app, /:key="accountGeneration"/);
});

test("personal summaries preserve authoritative totals, partial coverage, known zero and paired cache samples", () => {
  const value = { known_sum: "9007199254740993", known_samples: "1", unknown_samples: "0", partial_samples: "1" };
  assert.deepEqual(personalTokenValue(value, "1", true), { value: "9007199254740993", partial: true });
  assert.deepEqual(personalTokenValue(value, "1", false), { value: null, partial: false });
  assert.deepEqual(personalTokenValue({ known_sum: "0", known_samples: "0", unknown_samples: "1" }, "1", true), { value: null, partial: false });
  assert.deepEqual(personalTokenValue({ known_sum: "0", known_samples: "0", unknown_samples: "0" }, "0", true), { value: "0", partial: false });
  const wallet = { currency: "CNY", known_debit_picos: "0", complete_debit_picos: "0", state: "PARTIAL" };
  assert.equal(personalWalletText(wallet, true, "unknown"), "CNY 0.000", "posted zero remains known independently of settlement completeness");
  assert.equal(personalWalletText({ ...wallet, state: "UNKNOWN", complete_debit_picos: null }, true, "unknown"), "CNY unknown");
  assert.equal(personalWalletText({ ...wallet, known_debit_picos: "1234567890000", complete_debit_picos: null }, true, "unknown"), "CNY 1.235");
  assert.equal(personalWalletText({ ...wallet, complete_debit_picos: null }, true, "unknown"), "CNY 0.000");
  assert.equal(personalWalletText(wallet, false, "unknown"), "CNY unknown");
  assert.equal(personalCacheRatio({ read_tokens: "0", total_input_tokens: "9", valid_samples: "2" }, true), "0.0%");
  assert.equal(personalCacheRatio({ read_tokens: "0", total_input_tokens: "0", valid_samples: "0" }, true), null);
  assert.equal(personalSuccessRate("0", "0", true), null); assert.equal(personalSuccessRate("1", "2", true), "50.00%");
});
