import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { savedUsageRows, usageQuantitiesNeedingAttention, recordUsageLabelKey } from "../src/pages/record/composables/recordUsageCost.ts";
const usage = (extra = {}) => ({ measure: "TOKEN", direction: "INPUT", modality: "TEXT", cache_kind: "UNCACHED", purpose: "STANDARD", accounting_role: "CHARGEABLE", quantity: "1", source: "PROVIDER_REPORTED", ...extra });
const price = (amount) => ({ unit_amount_picos: amount, amount_picos: amount });
test("Record list and overview display User attribution while retaining Key diagnostics", async () => {
  const root = new URL("../src/pages/record/", import.meta.url);
  const [table, overview, diagnostics] = await Promise.all([
    readFile(new URL("components/RecordTable.vue", root), "utf8"),
    readFile(new URL("components/RecordOverviewPanel.vue", root), "utf8"),
    readFile(new URL("components/RecordDiagnosticsPanel.vue", root), "utf8"),
  ]);
  assert.match(table, /recordOwner\(record\)\.name/);
  assert.doesNotMatch(table, /record\.api_key_name|record\.api_key_mask|record\.provider_name/);
  assert.match(overview, /recordOwner\(record\)\.name/);
  assert.match(overview, /hasRecordConsumerKey\(record\)/);
  assert.match(overview, /record\.api_key_name/);
  assert.match(overview, /record\.api_key_mask/);
  assert.match(overview, /record\.provider_name/);
  for (const source of [table, overview]) assert.doesNotMatch(source, /getSelfKeys|getApiKey|loadKey/);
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

test("unpriced usage stays available without inventing prices and unknown remains distinct from rated zero", () => {
  const input = { usage: [usage({ quantity: "900" }), usage({ quantity: "0", direction: "OUTPUT" })] };
  assert.deepEqual(savedUsageRows(input).map(r => [r.quantity, r.price]), [["900", null], ["0", null]]);
});

test("saved pricing lineage uses immutable references and no current Catalog or synthetic sequence", async () => {
  const panel = await readFile(new URL("../src/pages/record/components/RecordUsageCostPanel.vue", import.meta.url), "utf8");
  for (const field of ["rate_card_version_id", "pricing_adjustment_id", "schedule.schedule_version_id"]) assert.ok(panel.includes(`owner.billing.${field}`));
  assert.match(panel, /ownerFinancialPresentation/);
  assert.match(panel, /primary_amount_picos/);
  assert.doesNotMatch(panel, /savedOwnerSubtotals|requestUsdShares|consistent/);
  assert.doesNotMatch(panel, /version_no|getRateCard|Date\.now|pricing_quantity/);
});
