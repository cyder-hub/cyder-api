import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("R7.4 navigation remains complete after the R7.5 operations entry", async () => {
  const [router, navigation, enSource, zhSource] = await Promise.all([
    readSource("src/router/index.ts"),
    readSource("src/router/nav-items.ts"),
    readSource("src/i18n/locales/en/messages.json"),
    readSource("src/i18n/locales/zh/messages.json"),
  ]);
  const locales = [JSON.parse(enSource), JSON.parse(zhSource)];

  assert.match(router, /path: "promotion"[\s\S]*name: "Promotion"/);
  assert.match(router, /titleKey: "promotionPage\.title"/);
  assert.match(navigation, /path: "\/promotion"[\s\S]*section: "governance"/);
  assert.match(router, /path: "cost"[\s\S]*titleKey: "costPage\.title"/);
  assert.match(navigation, /path: "\/cost"[\s\S]*section: "operations"/);

  for (const messages of locales) {
    assert.ok(messages.sidebar.promotion);
    assert.ok(messages.sidebar.cost);
    assert.ok(messages.costPage.title);
    assert.ok(messages.promotionPage.title);
    assert.ok(messages.providerEditPage.sources.reportedCost.label);
    assert.ok(messages.recordPage.detail.tabs.cost);
    assert.ok(messages.recordPage.cost.rerate.title);
  }
});

test("Promotion actions, fields, and errors remain keyboard and narrow-screen reachable", async () => {
  const [page, cards, table, form] = await Promise.all([
    readSource("src/pages/promotion/PromotionPage.vue"),
    readSource("src/pages/promotion/components/PromotionCards.vue"),
    readSource("src/pages/promotion/components/PromotionTable.vue"),
    readSource("src/pages/promotion/components/PromotionFormDrawer.vue"),
  ]);

  assert.match(cards, /class="space-y-3 md:hidden"/);
  assert.match(table, /class="hidden[^\"]*md:block"/);
  for (const action of ["edit", "cancel", "terminate", "openTarget"]) {
    assert.match(cards, new RegExp(`emit\\('${action}'`));
    assert.match(page, new RegExp(`@${action.replace(/[A-Z]/g, (letter) => `-${letter.toLowerCase()}`)}=`));
  }
  const iconButtons = table.match(/<Button\b[^>]*size="icon-sm"[^>]*>/g) ?? [];
  assert.ok(iconButtons.length >= 3);
  for (const button of iconButtons) assert.match(button, /:aria-label=/);

  assert.match(form, /:direction="isDesktop \? 'right' : 'bottom'"/);
  assert.match(form, /max-h-\[92dvh\][\s\S]*overflow-y-auto/);
  assert.match(form, /<DrawerTitle/);
  assert.match(form, /<DrawerDescription/);
  assert.match(form, /@submit\.prevent="submit"/);
  assert.match(form, /invalid\.focus\(\)/);
  assert.match(form, /serverErrorElement\.value\?\.focus\(\)/);
  assert.match(form, /role="alert"[\s\S]*tabindex="-1"/);
  for (const id of [
    "promotion-name",
    "promotion-description",
    "promotion-scope",
    "promotion-target",
    "promotion-discount",
    "promotion-starts-at",
    "promotion-ends-at",
  ]) {
    assert.match(form, new RegExp(`<Label for="${id}"`));
    assert.match(form, new RegExp(`id="${id}"`));
  }
  for (const id of [
    "promotion-target-error",
    "promotion-discount-error",
    "promotion-starts-at-error",
    "promotion-ends-at-error",
  ]) {
    assert.match(form, new RegExp(`aria-describedby=[^>]*${id}`));
    assert.match(form, new RegExp(`id="${id}"`));
  }
});

test("Provider Source and bootstrap controls preserve mobile action parity and accessible labels", async () => {
  const [sources, base] = await Promise.all([
    readSource("src/pages/provider-edit/components/ProviderSourceList.vue"),
    readSource("src/pages/provider-edit/components/ProviderBaseInfoForm.vue"),
  ]);

  assert.match(sources, /class="grid grid-cols-1 gap-3 md:hidden"/);
  assert.match(sources, /class="hidden[^\"]*md:block"/);
  for (const handler of [
    "emit('checkSource'",
    "openEdit(source)",
    "toggleEnabled(source)",
    "emit('requestPatch'",
    "toggleDefault(source)",
    "deleteSource(source)",
  ]) {
    assert.ok(sources.includes(handler), `${handler} remains reachable in the Source card`);
  }
  assert.match(sources, /:direction="isDesktop \? 'right' : 'bottom'"/);
  assert.match(sources, /max-h-\[92dvh\][\s\S]*overflow-y-auto/);
  assert.match(sources, /<DrawerTitle/);
  assert.match(sources, /<DrawerDescription/);
  assert.match(sources, /role="alert"[\s\S]*tabindex="-1"/);
  assert.match(sources, /saveErrorElement\.value\?\.focus\(\)/);

  for (const [source, ids] of [
    [sources, ["source_profile_type", "source_reported_cost_profile", "source_base_url"]],
    [base, [
      "provider_name",
      "provider_key",
      "provider_api_key_mode",
      "provider_bootstrap_api_key",
      "provider_bootstrap_model_name",
      "provider_bootstrap_model_kind",
      "provider_bootstrap_profile_type",
      "bootstrap_reported_cost_profile",
      "provider_bootstrap_base_url",
    ]],
  ]) {
    for (const id of ids) {
      assert.match(source, new RegExp(`(?:for|\\:for)=[^>]*${id}`));
      assert.match(source, new RegExp(`id="${id}"`));
    }
  }
  assert.match(sources, /aria-labelledby="source-reported-cost-readonly-label"/);
  assert.match(base, /aria-labelledby="bootstrap-reported-cost-readonly-label"/);
  assert.match(sources, /:for="`source-operation-path-\$\{operation\.key\}`"/);
  assert.match(base, /:for="`quick-source-path-\$\{operation\.key\}`"/);

  const iconButtons = sources.match(/<Button\b[^>]*size="icon-sm"[^>]*>/g) ?? [];
  assert.ok(iconButtons.length >= 5);
  for (const button of iconButtons) assert.match(button, /:aria-label=/);
});

test("Record Cost keeps server facts operable with accessible disclosure and rerate behavior", async () => {
  const [page, drawer, panel, revision, state] = await Promise.all([
    readSource("src/pages/record/RecordPage.vue"),
    readSource("src/pages/record/components/RecordDetailDrawer.vue"),
    readSource("src/pages/record/components/RecordCostPanel.vue"),
    readSource("src/pages/record/components/RecordCostRevisionCard.vue"),
    readSource("src/pages/record/composables/useRecordCost.ts"),
  ]);

  assert.match(drawer, /overflow-x-auto/);
  assert.match(drawer, /TabsTrigger value="cost"/);
  assert.match(page, /parsed\.recordTab === "cost"[\s\S]*cost\.load/);
  assert.match(page, /previousTab === "cost"[\s\S]*cost\.reset/);
  assert.match(state, /AbortController/);

  assert.match(panel, /grid grid-cols-1/);
  assert.match(panel, /class="w-full sm:w-auto"/);
  assert.match(panel, /<DialogTitle/);
  assert.match(panel, /<DialogDescription/);
  assert.match(panel, /<Label for="record-cost-rerate-reason"/);
  assert.match(panel, /id="record-cost-rerate-reason"/);
  assert.match(panel, /aria-describedby="reasonError/);
  assert.match(panel, /rerateErrorElement\.value\?\.focus\(\)/);
  assert.match(panel, /role="alert"[\s\S]*tabindex="-1"/);
  assert.match(revision, /<details/);
  assert.match(revision, /<summary/);
  assert.doesNotMatch(`${panel}\n${revision}`, /\.reduce\(|known_subtotal\s*[+*]/);
});

test("R7.4 surfaces contain no retired cost contract, placeholder page, or unwired action", async () => {
  const [promotion, sources, record, router, legacyGuard] = await Promise.all([
    readSource("src/pages/promotion/PromotionPage.vue"),
    readSource("src/pages/provider-edit/components/ProviderSourceList.vue"),
    readSource("src/pages/record/components/RecordCostPanel.vue"),
    readSource("src/router/index.ts"),
    readSource("tests/legacy-cost-removal.test.mjs"),
  ]);
  const scoped = `${promotion}\n${sources}\n${record}\n${router}`;

  assert.doesNotMatch(scoped, /Coming soon|coming soon|cost-explorer|costExplorer/);
  assert.match(promotion, /@edit="openEdit"/);
  assert.match(promotion, /@submit="submitForm"/);
  assert.match(sources, /@click="save"/);
  assert.match(record, /@click="openRerate"/);
  assert.match(record, /@submit\.prevent="submitRerate"/);

  for (const guard of [
    "src/services/cost.ts",
    "src/services/types/cost.ts",
    "manager\\/api\\/cost",
    "services|types",
  ]) {
    assert.ok(legacyGuard.includes(guard), `${guard} legacy removal guard remains`);
  }
});
