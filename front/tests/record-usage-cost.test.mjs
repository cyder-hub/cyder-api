import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  buildRecordUsageCostView,
  recordUsageLabelKey,
} from "../src/pages/record/composables/recordUsageCost.ts";

const t = (key, params) =>
  params ? `${key}:${JSON.stringify(params)}` : key;
const quantity = (value) => new Intl.NumberFormat("en-US").format(value);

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

const usageQuantity = (overrides) => ({
  component_ordinal: 0,
  quantity_ordinal: 0,
  measure: "TOKEN",
  direction: "INPUT",
  modality: "TEXT",
  cache_kind: "UNCACHED",
  purpose: "STANDARD",
  observation_scope: "COMPONENT",
  accounting_role: "BILLABLE_LEAF",
  availability: "KNOWN",
  quantity: 1,
  source: "PROVIDER_REPORTED",
  unknown_reason: null,
  ...overrides,
});

const costLine = (overrides) => ({
  component_ordinal: 0,
  line_ordinal: 0,
  selector_kind: "USAGE",
  measure: "TOKEN",
  direction: "INPUT",
  modality: "TEXT",
  cache_kind: "UNCACHED",
  purpose: "STANDARD",
  observation_scope: "COMPONENT",
  quantity: 1,
  pricing_quantity: 1_000_000,
  unit_amount_picos: 3_000_000_000_000,
  amount_picos: 3_000_000_000_000,
  unit_price_source: "RATE_CARD",
  image_result_id: null,
  ...overrides,
});

const record = (overrides) => ({
  usage_quantities: [],
  image_results: [],
  cost_components: [],
  cost_lines: [],
  credit_settlement: null,
  cost: {
    rating_status: null,
    component_count: 0,
    unknown_component_count: 0,
    single_source_currency: null,
    known_source_amount_picos: null,
    usd_amount_picos: null,
  },
  ...overrides,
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

test("combined usage and cost view hides zero quantities and pairs Rate Card lines", () => {
  const view = buildRecordUsageCostView(
    record({
      usage_quantities: [
        usageQuantity({ quantity: 1_500, quantity_ordinal: 0 }),
        usageQuantity({
          quantity_ordinal: 1,
          cache_kind: "READ",
          quantity: 400,
        }),
        usageQuantity({ quantity_ordinal: 2, direction: "OUTPUT", quantity: 0 }),
        usageQuantity({
          quantity_ordinal: 3,
          direction: "OUTPUT",
          purpose: "STANDARD",
          availability: "UNKNOWN",
          quantity: null,
          unknown_reason: "PROVIDER_OMITTED",
        }),
        usageQuantity({
          quantity_ordinal: 4,
          measure: "IMAGE",
          direction: "OUTPUT",
          modality: "IMAGE",
          cache_kind: "NOT_APPLICABLE",
          purpose: "FINAL_IMAGE",
          availability: "NOT_APPLICABLE",
          quantity: null,
        }),
      ],
      cost_components: [
        {
          component_ordinal: 0,
          component_role: "PRIMARY",
          provider_id: 1,
          model_id: 10,
          rating_status: "RATED",
          source_currency_code: "USD",
          source_amount_picos: 12_000_000_000_000,
          usd_amount_picos: 12_000_000_000_000,
        },
      ],
      cost_lines: [
        costLine({
          line_ordinal: 0,
          quantity: 1_500,
          amount_picos: 4_500_000_000_000,
        }),
        costLine({
          line_ordinal: 1,
          cache_kind: "READ",
          quantity: 400,
          unit_amount_picos: 1_000_000_000_000,
          amount_picos: 400_000_000_000,
        }),
        costLine({
          component_ordinal: 0,
          line_ordinal: 2,
          selector_kind: "REQUEST_COUNT",
          measure: null,
          direction: null,
          modality: null,
          cache_kind: null,
          purpose: null,
          observation_scope: null,
          quantity: 1,
          pricing_quantity: 1,
          unit_amount_picos: 2_000_000_000,
          amount_picos: 2_000_000_000,
        }),
      ],
      cost: {
        rating_status: "RATED",
        component_count: 1,
        unknown_component_count: 0,
        single_source_currency: "USD",
        known_source_amount_picos: 4_902_000_000_000,
        usd_amount_picos: 4_902_000_000_000,
      },
    }),
    t,
    quantity,
  );

  assert.equal(view.legacyUnvalued, false);
  assert.deepEqual(
    view.rows.map((row) => [row.labelKey, row.quantity, row.amount]),
    [
      ["uncachedInput", 1_500, "USD 4.5"],
      ["cacheRead", 400, "USD 0.4"],
      ["output", null, null],
      ["requestCount", 1, "USD 0.002"],
    ],
  );
  assert.equal(
    view.rows[0].unitPrice,
    "USD 3.00 / 1,000,000 recordV2.tokensUnit",
  );
  assert.equal(view.rows[2].unknownReason, "PROVIDER_OMITTED");
  assert.equal(
    view.rows[1].unitPrice,
    "USD 1.00 / 1,000,000 recordV2.tokensUnit",
  );
  assert.equal(
    view.rows[3].unitPrice,
    "USD 0.002 / recordV2.usageName.requestCount",
  );
});

test("free requests keep usage rows without any price or total", () => {
  const view = buildRecordUsageCostView(
    record({
      usage_quantities: [
        usageQuantity({ quantity: 900 }),
        usageQuantity({ quantity_ordinal: 1, direction: "OUTPUT", quantity: 120 }),
      ],
      cost_components: [
        {
          component_ordinal: 0,
          component_role: "PRIMARY",
          provider_id: 1,
          model_id: 10,
          rating_status: "FREE",
          source_currency_code: null,
          source_amount_picos: null,
          usd_amount_picos: null,
        },
      ],
      cost: {
        rating_status: "FREE",
        component_count: 1,
        unknown_component_count: 0,
        single_source_currency: null,
        known_source_amount_picos: null,
        usd_amount_picos: null,
      },
    }),
    t,
    quantity,
  );

  assert.equal(view.legacyUnvalued, true);
  assert.deepEqual(
    view.rows.map((row) => [row.labelKey, row.unitPrice, row.amount]),
    [
      ["uncachedInput", null, null],
      ["output", null, null],
    ],
  );
});

test("line prices and amounts use exact decimal strings beyond JavaScript safe integers", () => {
  const view = buildRecordUsageCostView(record({
    usage_quantities: [usageQuantity({ quantity: 1 })],
    cost_components: [{ component_ordinal: 0, source_currency_code: "USD", rating_status: "RATED" }],
    cost_lines: [costLine({
      unit_amount_picos: 9_007_199_254_740_992,
      unit_amount_picos_exact: "9007199254740993",
      amount_picos: 9_007_199_254_740_992,
      amount_picos_exact: "9007199254740993",
    })],
  }), t, quantity);
  assert.equal(view.rows[0].amount, "USD 9007.199254740993");
  assert.equal(view.rows[0].unitPrice, "USD 9007.199254740993 / 1,000,000 recordV2.tokensUnit");
});

test("saved pricing lineage renders the selected immutable version without synthetic sequence", async () => {
  const panel = await readFile(new URL("../src/pages/record/components/RecordUsageCostPanel.vue", import.meta.url), "utf8");
  for (const field of ["rate_card_id", "rate_card_version_id", "rate_card_effective_from", "rate_card_schema_version", "price_profile"]) assert.ok(panel.includes(`component.${field}`));
  assert.match(panel, /component\.schedule\?\.version_id/);
  assert.doesNotMatch(panel, /version_no|getRateCard|Date\.now/);
});
