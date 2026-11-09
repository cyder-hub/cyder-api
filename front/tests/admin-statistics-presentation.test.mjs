import test from "node:test";
import assert from "node:assert/strict";
import { adminRelativeChange, adminChangeText, adminSuccessChange, adminMoneyComparison, adminTrendLines, adminRateText, adminQuantileText, adminMoneyValues } from "../src/utils/adminStatisticsPresentation.ts";

const amount = (currency, original, usd) => ({ currency, amount_picos: String(original), usd_amount_picos: String(usd) });
test("wide comparisons retain new/zero/decrease and success-rate arithmetic", () => {
  assert.equal(adminRelativeChange("1", "0").kind, "NEW");
  assert.equal(adminChangeText(adminRelativeChange("0", "0")), "0%");
  assert.equal(adminChangeText(adminRelativeChange("0", "9")), "-100%");
  assert.equal(adminChangeText(adminRelativeChange("340282366920938463463374607431768211455", "340282366920938463463374607431768211455")), "0%");
  assert.equal(adminChangeText(adminSuccessChange({ numerator: "95", denominator: "100" }, { numerator: "90", denominator: "100" })), "+5%");
  assert.equal(adminSuccessChange(null, { numerator: "1", denominator: "1" }).kind, "UNAVAILABLE");
});
test("money comparisons select original only for one effective currency and preserve saved USD shares", () => {
  const same = adminMoneyComparison([amount("CNY", 140, 20)], [amount("CNY", 70, 20)]);
  assert.equal(same.currency, "CNY"); assert.equal(adminChangeText(same.change), "+100%");
  const mixed = adminMoneyComparison([amount("CNY", 140, 20), amount("USD", 5, 5)], [amount("USD", 20, 20)]);
  assert.equal(mixed.basis, "USD"); assert.equal(mixed.current, "25"); assert.equal(adminChangeText(mixed.change), "+25%");
  const wallet = adminMoneyComparison([amount("CNY", 1, 0)], []);
  assert.equal(wallet.current, "1"); assert.equal(wallet.change.kind, "NEW");
  assert.deepEqual(adminMoneyComparison([amount("CNY", 0, 0)], []).change, { kind: "RELATIVE", numerator: 0n, denominator: 1n });
  assert.equal(adminMoneyValues([amount("USD", 12340000, 12340000)], true)[0].text, "USD 0.00001234");
  assert.equal(adminMoneyValues([amount("USD", 12340000, 12340000)])[0].text, "USD 0.000");
});
test("six money lines retain corresponding original/USD tuples and zero-fill only absent bucket memberships", () => {
  const point = money => ({ bucket: {}, summary: { money } });
  const first = { pricing: [amount("CNY", 14, 2), amount("USD", 7, 7)], cost: [amount("CNY", 14, 2), amount("USD", 7, 7)], wallet: [amount("CNY", 1, 0), amount("USD", 3, 3)] };
  const second = { pricing: [amount("USD", 9, 9)], cost: [], wallet: [] };
  const points = [point(first), point(second)], saved = structuredClone(points);
  const lines = adminTrendLines(points, "money"); assert.equal(lines.length, 6);
  assert.deepEqual(lines.find(line => line.key === "wallet:CNY").exact, [{ value: "0", original_picos: "1", usd_picos: "0" }, { value: "0", original_picos: "0", usd_picos: "0" }]);
  assert.deepEqual(lines.find(line => line.key === "pricing:CNY").values, [2e-12, 0]);
  assert.deepEqual(points, saved);
  assert.deepEqual(adminTrendLines([point(second)], "money").map(line => line.key), ["pricing:USD"]);
  const noWallet = point({ pricing: [amount("USD", 0, 1)], cost: [], wallet: [] });
  assert.deepEqual(adminTrendLines([noWallet], "money").map(line => line.key), ["pricing:USD"], "a positive pricing USD share never invents a W=0 wallet series");
});
test("TPS uses exact integer rounding and quantiles show their actual interval", () => {
  const rate = (tokens, interval) => ({ output_tokens: tokens, interval_ms: interval, valid_samples: "1", missing_samples: "0", not_applicable_samples: "0" });
  assert.equal(adminRateText(rate("1", "3000")), "0.33 tok/s");
  assert.equal(adminRateText(rate("9007199254740993", "1000")), "9007199254740993 tok/s");
  assert.equal(adminRateText(rate("0", "0")), null);
  assert.equal(adminQuantileText({ lower_ms: "1000", upper_ms: "1999" }), "1–1.999 s");
  assert.equal(adminQuantileText({ lower_ms: "1000", upper_ms: null }), "≥1 s");
});


test("management, personal analysis and personal context retain their distinct preset contracts", async () => {
  const [{ADMIN_STATISTICS_PRESETS},{SELF_STATISTICS_PRESETS},{SELF_STATISTICS_TIME_PRESETS}] = await Promise.all([
    import("../src/services/types/adminStatistics.ts"),import("../src/services/types/selfStatistics.ts"),import("../src/services/types/selfStatisticsChunks.ts")]);
  assert.equal(ADMIN_STATISTICS_PRESETS.length,11);assert.equal(SELF_STATISTICS_TIME_PRESETS.length,8);assert.equal(SELF_STATISTICS_PRESETS.length,6);
  assert.equal(SELF_STATISTICS_PRESETS.includes("LAST_HOUR"),false);assert.equal(SELF_STATISTICS_TIME_PRESETS.includes("LAST_HOUR"),true);
  assert.equal(ADMIN_STATISTICS_PRESETS.includes("LAST_365_DAYS"),true);assert.equal(SELF_STATISTICS_TIME_PRESETS.includes("LAST_365_DAYS"),false);
});
