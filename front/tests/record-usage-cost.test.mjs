import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { savedUsageRows, savedOwnerSubtotals, usageQuantitiesNeedingAttention, recordUsageLabelKey } from "../src/pages/record/composables/recordUsageCost.ts";
const usage = (extra = {}) => ({ measure: "TOKEN", direction: "INPUT", modality: "TEXT", cache_kind: "UNCACHED", purpose: "STANDARD", accounting_role: "CHARGEABLE", quantity: "1", source: "PROVIDER_REPORTED", ...extra });
const price = (amount) => ({ unit_amount_picos: amount, amount_picos: amount });
test("Record list and overview display User attribution while retaining Key diagnostics", async () => {
  const root = new URL("../src/pages/record/", import.meta.url);
  const [table, overview, diagnostics] = await Promise.all([
    readFile(new URL("components/RecordTable.vue", root), "utf8"),
    readFile(new URL("components/RecordOverviewPanel.vue", root), "utf8"),
    readFile(new URL("components/RecordDiagnosticsPanel.vue", root), "utf8"),
  ]);
  assert.match(table, /record\.user_name/);
  assert.match(overview, /record\.user_name/);
  for (const source of [table, overview]) {
    assert.match(source, /record\.api_key_name/);
    assert.match(source, /record\.api_key_mask/);
    assert.match(source, /record\.provider_name/);
    assert.doesNotMatch(source, /getSelfKeys|getApiKey|loadKey/);
  }
  assert.match(overview, /record\.provider_credential_mask/);
  assert.ok(diagnostics.includes("diagnostic"));
});

test("usage labels stay short and operator-facing", () => {
  assert.equal(
    recordUsageLabelKey({ selector_kind: "REQUEST_COUNT" }),
    "requestCount",
  );
  assert.equal(
    recordUsageLabelKey({ measure: "TOKEN", direction: "INPUT", cache_kind: "UNCACHED" }),
    "uncachedInput",
  );
  assert.equal(
    recordUsageLabelKey({ measure: "TOKEN", direction: "INPUT", cache_kind: "READ" }),
    "cacheRead",
  );
  assert.equal(
    recordUsageLabelKey({ measure: "TOKEN", direction: "INPUT", cache_kind: "WRITE" }),
    "cacheWrite",
  );
  assert.equal(
    recordUsageLabelKey({
      measure: "TOKEN",
      direction: "OUTPUT",
      purpose: "REASONING",
    }),
    "reasoningOutput",
  );
  assert.equal(
    recordUsageLabelKey({ measure: "TOKEN", direction: "OUTPUT" }),
    "output",
  );
  assert.equal(
    recordUsageLabelKey({
      measure: "IMAGE",
      direction: "INPUT",
      purpose: "REFERENCE_IMAGE",
    }),
    "referenceImages",
  );
  assert.equal(
    recordUsageLabelKey({ measure: "IMAGE", direction: "OUTPUT" }),
    "outputImages",
  );
});


test("native usage keeps saved prices beside zero, detail and unknown quantities without a selector join", () => {
  const input = { usage: [usage({ quantity: "1500", price: price("4500000000000") }), usage({ quantity: "0", cache_kind: "READ", price: price("0") }), usage({ quantity: undefined, direction: "OUTPUT", unknown_reason: "PROVIDER_OMITTED" }), usage({ quantity: "1900", accounting_role: "DETAIL", purpose: "PROVIDER_TOTAL" })] };
  const rows = savedUsageRows(input, price("2000000000"));
  assert.deepEqual(rows.map(r => [r.labelKey, r.quantity, r.price?.amount_picos ?? null, r.detail]), [
    ["requestCount", "1", "2000000000", false], ["uncachedInput", "1500", "4500000000000", false], ["cacheRead", "0", "0", false], ["output", null, null, false], ["uncachedInput", "1900", null, true],
  ]);
  assert.equal(rows[3].unknownReason, "PROVIDER_OMITTED");
  assert.deepEqual(usageQuantitiesNeedingAttention(input), [input.usage[2]]);
  assert.equal(savedUsageRows({ usage: [usage({ quantity: "9007199254740993", price: price("9007199254740993") })] })[0].price.amount_picos, "9007199254740993");
});

test("image rows retain observed result class, dimensions and materialization within their owner", () => {
  const image = { result_id: "actual-tool-image", result_class: "PREVIEW", source: "PROVIDER_RESPONSE", downstream_materialized: false, spec: { dimensions: { width: 1024, height: 768, source: "PROVIDER_RESPONSE" }, quality: { value: "high", source: "PROVIDER_RESPONSE" } }, price: price("7") };
  const tool = { images: [image] };
  const rows = savedUsageRows(tool);
  assert.equal(rows.length, 1);
  assert.equal(rows[0].quantity, "1");
  assert.equal(rows[0].image, image);
  assert.equal(savedUsageRows({}).length, 0);
});

test("saved subtotals match the domain half-up boundary once including a wide pre-adjustment sum", () => {
  assert.deepEqual(savedOwnerSubtotals({ images: [{ price: price("1") }], adjustment_factor_ppm: 500000 }, "PARTIALLY_RATED", price("2")), { subtotal_before_picos: "3", subtotal_after_picos: "2" });
  const max = "9223372036854775807";
  assert.deepEqual(savedOwnerSubtotals({ images: [{ price: price(max) }], adjustment_factor_ppm: 500000 }, "RATED", price(max)), { subtotal_before_picos: "18446744073709551614", subtotal_after_picos: max });
  const unknown = { subtotal_before_picos: null, subtotal_after_picos: null };
  for (const state of ["UNRATED", "RATING_FAILED"]) assert.deepEqual(savedOwnerSubtotals({}, state), unknown);
  for (const state of ["RATED", "PARTIALLY_RATED", "NOT_BILLABLE"]) assert.deepEqual(savedOwnerSubtotals({}, state), { subtotal_before_picos: "0", subtotal_after_picos: "0" });
  assert.deepEqual(savedOwnerSubtotals({ images: [{ price: price(max) }] }, "RATED", price("1")), unknown);
  assert.deepEqual(savedOwnerSubtotals({}, "NOT_BILLABLE", price("1")), unknown);
  assert.deepEqual(savedOwnerSubtotals({ adjustment_factor_ppm: 10000001 }, "RATED"), unknown);
});

test("unpriced usage stays available without inventing prices and unknown remains distinct from rated zero", () => {
  const input = { usage: [usage({ quantity: "900" }), usage({ quantity: "0", direction: "OUTPUT" })] };
  assert.deepEqual(savedUsageRows(input).map(r => [r.quantity, r.price]), [["900", null], ["0", null]]);
  assert.equal(savedOwnerSubtotals(input, "UNRATED").subtotal_after_picos, null);
  assert.equal(savedOwnerSubtotals(input, "NOT_BILLABLE").subtotal_after_picos, "0");
});

test("saved pricing lineage uses immutable references and no current Catalog or synthetic sequence", async () => {
  const panel = await readFile(new URL("../src/pages/record/components/RecordUsageCostPanel.vue", import.meta.url), "utf8");
  for (const field of ["rate_card_version_id", "pricing_adjustment_id", "schedule.schedule_version_id"]) assert.ok(panel.includes(`owner.billing.${field}`));
  assert.match(panel, /savedOwnerSubtotals/);
  assert.match(panel, /owner\.saved\.subtotal_after_picos/);
  assert.doesNotMatch(panel, /version_no|getRateCard|Date\.now|pricing_quantity/);
});
