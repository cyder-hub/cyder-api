import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const read = (path) => readFile(new URL(`../${path}`, import.meta.url), "utf8");

test("shared table primitives expose opt-in body scrolling and sticky headers", async () => {
  const [table, header, style, layout] = await Promise.all([
    read("src/components/ui/table/Table.vue"),
    read("src/components/ui/table/TableHeader.vue"),
    read("src/style.css"),
    read("src/components/CrudPageLayout.vue"),
  ]);

  assert.match(table, /scroll\?: boolean/);
  assert.match(table, /data-scroll-owner/);
  assert.match(table, /overflow-auto/);
  assert.match(table, /overflow-y-hidden/);
  assert.match(header, /sticky\?: boolean/);
  assert.match(header, /data-sticky/);
  assert.match(header, /sticky top-0/);
  assert.match(style, /\.app-page--fill[\s\S]*height: 100%/);
  assert.match(style, /@media \(min-width: 768px\)[\s\S]*\.app-page--fill[\s\S]*overflow: hidden/);
  assert.doesNotMatch(
    style.match(/\.app-page--fill \{[\s\S]*?\}/)?.[0] ?? "",
    /overflow: hidden|(?:^|\n)\s*height: 100%/,
  );
  assert.match(style, /\.app-table-region[\s\S]*min-height: 0/);
  assert.match(layout, /stateMode\?: "replace" \| "inline"/);
  assert.match(layout, /stateMode === 'inline'/);
});

test("all main list pages opt into one table scroll owner and preserve page chrome", async () => {
  const [providerPage, providerTable, modelPage, modelTable, logicalPage, logicalTable, apiKeyPage, apiKeyTable, recordPage, recordTable, ratePage, rateTable, pricingPage, defaultLayout] = await Promise.all([
    read("src/pages/provider/ProviderPage.vue"),
    read("src/pages/provider/components/ProviderTable.vue"),
    read("src/pages/model/ModelPage.vue"),
    read("src/pages/model/components/ModelTable.vue"),
    read("src/pages/logical-model/LogicalModelPage.vue"),
    read("src/pages/logical-model/components/LogicalModelTable.vue"),
    read("src/pages/api-key/ApiKeyPage.vue"),
    read("src/pages/api-key/components/ApiKeyTable.vue"),
    read("src/pages/record/RecordPage.vue"),
    read("src/pages/record/components/RecordTable.vue"),
    read("src/pages/rate-card/RateCardPage.vue"),
    read("src/pages/rate-card/components/RateCardTable.vue"),
    read("src/pages/pricing-adjustment/PricingAdjustmentPage.vue"),
    read("src/layouts/DefaultLayout.vue"),
  ]);

  for (const source of [providerPage, modelPage, logicalPage, apiKeyPage, ratePage, pricingPage]) {
    assert.match(source, /state-mode="inline"/);
    assert.match(source, /page-class="app-page--fill"/);
    assert.match(source, /app-section--fill/);
  }
  for (const source of [providerTable, modelTable, logicalTable, apiKeyTable, recordTable, rateTable, pricingPage]) {
    assert.match(source, /<Table scroll>/);
    assert.match(source, /<TableHeader sticky>/);
    assert.match(source, /app-table-region/);
  }

  assert.match(recordPage, /data-record-scroll-root/);
  assert.match(recordTable, /data-table-pagination/);
  assert.doesNotMatch(recordTable, /hidden overflow-x-auto md:block/);
  assert.match(ratePage, /rateCardPage\.filters\.title/);
  assert.match(ratePage, /!store\.listLoading && !store\.listError && !isEmpty/);
  assert.match(ratePage, /data-table-pagination/);
  assert.match(pricingPage, /data-table-pagination/);
  assert.match(defaultLayout, /data-page-scroll-root/);
});

test("embedded and multi-section tables keep one local scroll owner per semantic region", async () => {
  const longTableFiles = [
    "src/pages/cost/components/CostRequestList.vue",
    "src/pages/provider-runtime/components/ProviderRuntimeTable.vue",
    "src/pages/provider-edit/components/ProviderSourceList.vue",
    "src/pages/provider-edit/components/ProviderModelList.vue",
    "src/pages/fx-rate/components/FxFactList.vue",
    "src/pages/dashboard/components/DashboardActiveRuntime.vue",
    "src/pages/dashboard/components/DashboardTaskSupervision.vue",
    "src/components/UsageChart.vue",
    "src/pages/rate-card/components/RateCardVersionPreview.vue",
  ];
  const naturalTableFiles = [
    "src/components/request-patch/RequestPatchVariantManager.vue",
    "src/pages/dashboard/components/DashboardPeriodOverview.vue",
    "src/pages/rate-card/components/RateCardPreviewPanel.vue",
    "src/pages/rate-card/components/RateCardVersionEditor.vue",
    "src/pages/record/components/RecordCostPanel.vue",
    "src/pages/record/components/RecordOverviewPanel.vue",
  ];
  const sources = await Promise.all(
    [...longTableFiles, ...naturalTableFiles].map(async (path) => [
      path,
      await read(path),
    ]),
  );

  for (const [path, source] of sources) {
    assert.match(source, /<Table(?:\s|>)/, `${path}: table call should remain discoverable`);
    assert.doesNotMatch(source, /<table\b/, `${path}: raw table markup must use the shared primitive`);
  }

  for (const path of longTableFiles) {
    const source = Object.fromEntries(sources)[path];
    assert.match(source, /<Table scroll/, `${path}: long table should own vertical and horizontal scroll`);
    assert.match(source, /<TableHeader sticky/, `${path}: long table should keep its header visible`);
    assert.match(source, /max-h-/, `${path}: long table should have a local bound`);
    assert.doesNotMatch(source, /(?:app-scroll-x|overflow-x-auto)/, `${path}: long table must not have a duplicate outer horizontal owner`);
  }

  for (const path of naturalTableFiles) {
    const source = Object.fromEntries(sources)[path];
    assert.doesNotMatch(source, /<Table scroll/, `${path}: short table should retain natural height`);
    assert.doesNotMatch(source, /(?:app-scroll-x|overflow-x-auto)/, `${path}: short table must use the shared table horizontal owner`);
  }

  const allVueSources = await Promise.all(
    [
      ...longTableFiles,
      ...naturalTableFiles,
      "src/pages/provider/components/ProviderTable.vue",
      "src/pages/model/components/ModelTable.vue",
      "src/pages/logical-model/components/LogicalModelTable.vue",
      "src/pages/api-key/components/ApiKeyTable.vue",
      "src/pages/record/components/RecordTable.vue",
      "src/pages/rate-card/components/RateCardTable.vue",
      "src/pages/pricing-adjustment/PricingAdjustmentPage.vue",
    ].map((path) => read(path)),
  );
  assert.equal(
    allVueSources.filter((source) => /<table\b/.test(source)).length,
    0,
    "all application table calls should use the shared primitive",
  );
});
