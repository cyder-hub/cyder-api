import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  COST_RECORD_RETURN_STATE,
  buildCostContextLocation,
  buildProviderSourceLocation,
  buildRateCardCostLocation,
  buildRecordCostLocation,
  costSourceAnchor,
} from "../src/pages/cost/composables/costContextLinks.ts";
import { parseCostRouteState } from "../src/pages/cost/composables/useCostRouteState.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");
const NOW = 1_800_000_000_000;

test("API Key, Model, Provider, and Rate Card links open canonical prefiltered Cost scopes", () => {
  for (const [filter, key, expected] of [
    [{ api_key_id: 11 }, "api_key_id", "11"],
    [{ model_id: 22 }, "model_id", "22"],
    [{ provider_id: 33 }, "provider_id", "33"],
  ]) {
    const location = buildCostContextLocation(filter, NOW, "Asia/Shanghai");
    assert.equal(location.name, "Cost");
    assert.equal(location.query[key], expected);
    assert.equal(location.query.start_time, String(NOW - 30 * 24 * 60 * 60 * 1_000));
    assert.equal(location.query.end_time, String(NOW));
    assert.equal(location.query.timezone, "Asia/Shanghai");
    assert.equal(location.query.interval, "AUTO");
    assert.equal(location.query.top_n, "5");
  }

  const rateCard = buildRateCardCostLocation("CHAT", "usd", NOW, "UTC");
  assert.equal(rateCard.query.model_kind, "CHAT");
  assert.equal(rateCard.query.currency, "USD");
  assert.equal("rate_card_id" in rateCard.query, false);
  const canonical = parseCostRouteState(rateCard.query, NOW, "UTC");
  assert.equal(canonical.state.filters.model_kind, "CHAT");
  assert.equal(canonical.state.filters.currency_code, "USD");
});

test("Source anchors and Request Record drawer links preserve exact historical context and return state", () => {
  assert.equal(costSourceAnchor(44), "cost-source-44");
  assert.deepEqual(buildProviderSourceLocation(33, 44), {
    name: "ProviderEdit",
    params: { id: 33 },
    query: { tab: "sources" },
    hash: "#cost-source-44",
  });
  assert.deepEqual(buildRecordCostLocation("req_fixture"), {
    name: "Record",
    query: { request_id: "req_fixture", record_tab: "cost" },
    state: { [COST_RECORD_RETURN_STATE]: true },
  });
});

test("all context entry components expose Cost actions and exact detail deep links", async () => {
  const [
    apiKeyPage,
    apiKeyDrawer,
    modelPage,
    modelTable,
    modelCards,
    providerPage,
    providerTable,
    providerCards,
    rateCardPage,
    rateCardTable,
    rateCardCards,
    costDrawer,
    recordPage,
    sourceList,
    providerEdit,
  ] = await Promise.all([
    readSource("src/pages/api-key/ApiKeyPage.vue"),
    readSource("src/pages/api-key/components/ApiKeyDetailDrawer.vue"),
    readSource("src/pages/model/ModelPage.vue"),
    readSource("src/pages/model/components/ModelTable.vue"),
    readSource("src/pages/model/components/ModelCards.vue"),
    readSource("src/pages/provider/ProviderPage.vue"),
    readSource("src/pages/provider/components/ProviderTable.vue"),
    readSource("src/pages/provider/components/ProviderCards.vue"),
    readSource("src/pages/rate-card/RateCardPage.vue"),
    readSource("src/pages/rate-card/components/RateCardTable.vue"),
    readSource("src/pages/rate-card/components/RateCardCards.vue"),
    readSource("src/pages/cost/components/CostRequestDrawer.vue"),
    readSource("src/pages/record/RecordPage.vue"),
    readSource("src/pages/provider-edit/components/ProviderSourceList.vue"),
    readSource("src/pages/provider-edit/ProviderEditPage.vue"),
  ]);

  assert.match(apiKeyPage, /buildCostContextLocation\(\{ api_key_id: id \}\)/);
  assert.match(apiKeyDrawer, /apiKeyPage\.actions\.viewCosts/);
  assert.match(modelPage, /buildCostContextLocation\(\{ model_id: id \}\)/);
  assert.match(modelTable, /\$emit\('cost', model\.id\)/);
  assert.match(modelCards, /\$emit\('cost', model\.id\)/);
  assert.match(providerPage, /buildCostContextLocation\(\{ provider_id: provider\.id \}\)/);
  assert.match(providerTable, /\$emit\('cost', provider\)/);
  assert.match(providerCards, /\$emit\('cost', provider\)/);
  assert.match(rateCardPage, /buildRateCardCostLocation\(card\.model_kind, card\.currency_code\)/);
  assert.match(rateCardTable, /emit\('cost', card\)/);
  assert.match(rateCardCards, /emit\('cost', card\)/);

  assert.match(costDrawer, /name: 'RateCardEdit'/);
  assert.match(costDrawer, /buildProviderSourceLocation\(request\.provider_id, request\.source_id\)/);
  assert.match(costDrawer, /buildRecordCostLocation\(request\.request_id\)/);
  assert.match(sourceList, /:id="costSourceAnchor\(source\.id\)"/);
  assert.match(sourceList, /:data-cost-source-id="source\.id"/);
  assert.match(providerEdit, /scrollIntoView\(\{ block: "center" \}\)/);
  assert.match(recordPage, /historyState\[COST_RECORD_RETURN_STATE\] === true[\s\S]*router\.back\(\)/);
});

test("deleted resources remain snapshot-only and URL scopes survive share and reload", async () => {
  const [drawer, filter, types] = await Promise.all([
    readSource("src/pages/cost/components/CostRequestDrawer.vue"),
    readSource("src/pages/cost/components/CostFilterPanel.vue"),
    readSource("src/services/types/costAnalysis.ts"),
  ]);
  assert.match(drawer, /v-if="request\.provider_exists && request\.provider_id"/);
  assert.match(drawer, /request\.source_exists && request\.source_id/);
  assert.match(drawer, /request\.model_exists && request\.model_id/);
  assert.match(drawer, /request\.local_cost\.rate_card_exists/);
  assert.match(drawer, /snapshotUnavailable\(request\.provider_name\)/);
  assert.match(drawer, /costPage\.detail\.snapshotEvidence/);
  assert.doesNotMatch(drawer, /getProvider|getModelDetail|getRateCard/);
  assert.match(filter, /costPage\.filter\.snapshotUnavailable/);
  assert.match(types, /provider_id: number \| null;[\s\S]*provider_name: string \| null;/);
  assert.match(types, /provider_exists: boolean;/);
  assert.match(types, /rate_card_exists: boolean;/);

  const shared = buildCostContextLocation({ provider_id: 91 }, NOW, "UTC");
  const reloaded = parseCostRouteState(shared.query, NOW + 5_000, "Asia/Shanghai");
  assert.equal(reloaded.state.filters.provider_id, 91);
  assert.equal(reloaded.state.range.start_time, Number(shared.query.start_time));
  assert.equal(reloaded.state.range.end_time, NOW);
  assert.equal(reloaded.state.timezone, "UTC");
});

test("320px, 768px, and desktop contracts keep filters, details, charts, export, and rebuild operable", async () => {
  const [page, filters, charts, requests, drawer, exportDialog, recovery] =
    await Promise.all([
      readSource("src/pages/cost/CostPage.vue"),
      readSource("src/pages/cost/components/CostFilterPanel.vue"),
      readSource("src/pages/cost/components/CostAnalysisCharts.vue"),
      readSource("src/pages/cost/components/CostRequestList.vue"),
      readSource("src/pages/cost/components/CostRequestDrawer.vue"),
      readSource("src/pages/cost/components/CostExportDialog.vue"),
      readSource("src/pages/cost/components/CostRecoveryDialog.vue"),
    ]);

  assert.match(page, /app-page overflow-x-hidden/);
  assert.match(filters, /grid-cols-1[\s\S]*sm:grid-cols-2[\s\S]*xl:grid-cols-4/);
  assert.match(filters, /grid-cols-4/);
  assert.match(charts, /overflow-x-auto[\s\S]*min-w-\[42rem\]/);
  assert.match(requests, /md:hidden/);
  assert.match(requests, /hidden overflow-hidden[\s\S]*md:block/);
  assert.match(drawer, /useMediaQuery\("\(min-width: 768px\)"\)/);
  assert.match(drawer, /isDesktop \? 'right' : 'bottom'/);
  assert.match(drawer, /max-h-\[92dvh\]/);
  for (const dialog of [exportDialog, recovery]) {
    assert.match(dialog, /w-full sm:w-auto/);
  }
  assert.match(recovery, /status\?\.mode === 'REBUILDING'/);
});

test("Cost Explorer messages, glossary terms, and closed label registries stay bilingual", async () => {
  const [enMessages, zhMessages, enGlossary, zhGlossary, labels] =
    await Promise.all([
      readSource("src/i18n/locales/en/messages.json").then(JSON.parse),
      readSource("src/i18n/locales/zh/messages.json").then(JSON.parse),
      readSource("src/i18n/locales/en/glossary.json").then(JSON.parse),
      readSource("src/i18n/locales/zh/glossary.json").then(JSON.parse),
      readSource("src/pages/cost/composables/costLabels.ts"),
    ]);
  for (const messages of [enMessages, zhMessages]) {
    assert.ok(messages.apiKeyPage.actions.viewCosts);
    assert.ok(messages.modelPage.actions.viewCosts);
    assert.ok(messages.providerPage.viewCosts);
    assert.ok(messages.rateCardPage.actions.viewMatchingCosts);
    assert.ok(messages.costPage.detail.contextUnavailable);
    assert.equal(Object.keys(messages.costPage.contextState).length, 4);
    assert.equal(Object.keys(messages.costPage.comparisonReason).length, 7);
  }
  assert.deepEqual(Object.keys(enGlossary), Object.keys(zhGlossary));
  for (const key of ["cost_analysis", "cost_explorer", "rate_card"]) {
    assert.ok(enGlossary[key]);
    assert.ok(zhGlossary[key]);
  }
  assert.match(labels, /Record<CostAnalysisGapCode, string>/);
  assert.match(labels, /Record<CostAnalysisReportedComparisonReason, string>/);
  assert.doesNotMatch(labels, /`costPage\./);
});
