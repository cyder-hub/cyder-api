import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  MODEL_BILLING_MODES,
  buildModelBillingReadinessView,
} from "../src/pages/model/composables/modelBillingViewModel.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("billing readiness view is closed over the four server-owned states", () => {
  assert.deepEqual(MODEL_BILLING_MODES, ["FREE", "METERED"]);

  const free = buildModelBillingReadinessView("FREE");
  const ready = buildModelBillingReadinessView("METERED_READY");
  const missingCard = buildModelBillingReadinessView("RATE_CARD_NOT_READY");
  const missingFx = buildModelBillingReadinessView("FX_NOT_READY");

  assert.equal(free.needsRateCardAction, false);
  assert.equal(ready.needsRateCardAction, false);
  assert.equal(missingCard.needsRateCardAction, true);
  assert.equal(missingFx.needsRateCardAction, false);
  assert.match(free.labelKey, /\.FREE\.label$/);
  assert.match(ready.labelKey, /\.METERED_READY\.label$/);
  assert.match(missingCard.labelKey, /\.RATE_CARD_NOT_READY\.label$/);
  assert.match(missingFx.labelKey, /\.FX_NOT_READY\.label$/);
});

test("model create defaults visually to FREE, submits the selected mode, and reloads readiness", async () => {
  const source = await readSource(
    "src/pages/model-edit/components/ModelCreateSheet.vue",
  );

  assert.match(source, /billingMode = ref<BillingMode>\("FREE"\)/);
  assert.match(source, /billingMode\.value = "FREE"/);
  assert.match(source, /v-model="billingMode"/);
  assert.match(source, /billing_mode: billingMode\.value/);
  assert.match(source, /getModelDetail\(saved\.id\)/);
  assert.match(source, /billing_readiness: detail\.billing_readiness/);
  assert.match(source, /reloadAfterCreateFailed/);
  assert.doesNotMatch(source, /billing_mode:\s*"FREE"/);
});

test("model edit submits future mode changes and accepts readiness only from reload", async () => {
  const [state, form] = await Promise.all([
    readSource("src/pages/model-edit/composables/useModelEdit.ts"),
    readSource("src/pages/model-edit/components/ModelBaseInfoForm.vue"),
  ]);

  assert.match(form, /v-model="editingData\.billing_mode"/);
  assert.doesNotMatch(form, /modelBilling\.futureOnlyHelp/);
  assert.match(state, /billing_mode: editingData\.value\.billing_mode/);
  assert.match(state, /updateModel\(editingData\.value\.id, payload\)/);
  assert.match(state, /reloaded = await modelService\.getModelDetail/);
  assert.match(state, /modelDetail\.value = reloaded/);
  assert.match(state, /reloadAfterSaveFailed/);
  assert.doesNotMatch(state, /rate_card[^\n]*\?[^\n]*billing_mode/);
});

test("provider onboarding keeps billing explicit while saved rows edit through the shared drawer", async () => {
  const [providerState, baseForm, modelList] = await Promise.all([
    readSource("src/pages/provider-edit/composables/providerEditState.ts"),
    readSource("src/pages/provider-edit/components/ProviderBaseInfoForm.vue"),
    readSource("src/pages/provider-edit/components/ProviderModelList.vue"),
  ]);

  assert.match(providerState, /billing_mode: "FREE"/);
  assert.match(providerState, /billing_mode: form\.billing_mode/);
  assert.match(baseForm, /v-model="quickStart\.billing_mode"/);
  assert.match(baseForm, /provider-bootstrap-billing-mode/);
  assert.doesNotMatch(modelList, /v-model="model\.billing_mode"/);
  assert.doesNotMatch(modelList, /handleSaveSingleModel/);
  assert.match(modelList, /<ModelEditSheet/);
  assert.match(modelList, /<ModelBillingStatus/);
  assert.match(modelList, /DropdownMenuItem[^>]*@select="handleOpenModelEditSheet/);
  assert.match(modelList, /md:hidden/);
});

test("list shows compact billing details while model detail keeps Rate Card management", async () => {
  const [table, cards, billingCell, badge, page, sheet, rateCardPanel] = await Promise.all([
    readSource("src/pages/model/components/ModelTable.vue"),
    readSource("src/pages/model/components/ModelCards.vue"),
    readSource("src/pages/model/components/ModelBillingCell.vue"),
    readSource("src/pages/model/components/ModelBillingStatus.vue"),
    readSource("src/pages/model-edit/ModelEditPage.vue"),
    readSource("src/pages/model-edit/components/ModelEditSheet.vue"),
    readSource("src/pages/model-edit/components/ModelRateCardPanel.vue"),
  ]);

  for (const source of [table, cards]) {
    assert.match(source, /ModelBillingCell/);
    assert.doesNotMatch(source, /ModelBillingStatus/);
  }
  assert.match(billingCell, /model\.billing_mode/);
  assert.match(billingCell, /getRateCard/);
  assert.match(billingCell, /TooltipContent/);
  assert.match(badge, /role="status"/);
  assert.match(badge, /:aria-label=/);
  assert.match(page, /<ModelRateCardPanel/);
  assert.match(page, /TabsTrigger value="billing"/);
  assert.match(sheet, /TabsTrigger value="billing"/);
  assert.match(sheet, /<ModelRateCardPanel/);
  assert.match(sheet, /<ModelPricingAdjustmentDrawer/);
  assert.match(rateCardPanel, /billingMode === "FREE"/);
  assert.match(rateCardPanel, /descriptionFree/);
  assert.match(rateCardPanel, /descriptionMetered/);
});

test("English and Chinese copy names all readiness states and future-only semantics", async () => {
  const [english, chinese] = await Promise.all([
    readSource("src/i18n/locales/en/messages.json").then(JSON.parse),
    readSource("src/i18n/locales/zh/messages.json").then(JSON.parse),
  ]);

  for (const messages of [english, chinese]) {
    assert.ok(messages.modelBilling.futureOnlyHelp);
    assert.ok(messages.modelBilling.serverOwnedHelp);
    assert.ok(messages.modelBilling.openRateCard);
    assert.deepEqual(Object.keys(messages.modelBilling.readiness).sort(), [
      "FREE",
      "FX_NOT_READY",
      "METERED_READY",
      "RATE_CARD_NOT_READY",
    ]);
    assert.ok(messages.modelEditPage.alert.reloadAfterSaveFailed);
    assert.ok(messages.modelEditPage.alert.reloadAfterCreateFailed);
  }
});
