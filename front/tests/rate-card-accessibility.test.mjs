import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const read = (path) => readFile(new URL(path, import.meta.url), "utf8");

test("Rate Card icon-only editor controls have localized accessible names", async () => {
  const editor = await read("../src/pages/rate-card/components/RateCardDraftEditor.vue");
  const iconButtons = editor.match(/<Button\b[^>]*size="icon-sm"[^>]*>/g) ?? [];
  assert.ok(iconButtons.length >= 7);
  for (const button of iconButtons) {
    assert.match(button, /:aria-label=/);
  }
  assert.match(editor, /moveTierUp/);
  assert.match(editor, /moveTierDown/);
  assert.match(editor, /removeTierMeter/);
  assert.match(editor, /removeWindow/);
});

test("Rate Card forms link labels to repeated inputs and Select triggers", async () => {
  const [editor, preview, list, create, model] = await Promise.all([
    read("../src/pages/rate-card/components/RateCardDraftEditor.vue"),
    read("../src/pages/rate-card/components/RateCardPreviewPanel.vue"),
    read("../src/pages/rate-card/RateCardPage.vue"),
    read("../src/pages/rate-card/RateCardNewPage.vue"),
    read("../src/pages/model-edit/components/ModelRateCardPanel.vue"),
  ]);
  for (const id of [
    "base-item-${index}-amount",
    "tier-${tierIndex}-item-${itemIndex}-quantity",
    "tou-${index}-weekday",
  ]) {
    assert.match(editor, new RegExp(id.replaceAll("$", "\\$")));
  }
  assert.match(preview, /for="rate-card-preview-source"/);
  assert.match(preview, /id="rate-card-preview-outcome"/);
  assert.match(list, /id="rate-card-model-kind-filter"/);
  assert.match(list, /id="rate-card-page-size"/);
  assert.match(create, /id="new-rate-card-model-kind"/);
  assert.match(create, /id="new-rate-card-currency"/);
  assert.match(model, /id="quick-rate-currency"/);
});

test("Draft, timeline, outcome, issue, and Model binding terminology is localized", async () => {
  const [enSource, zhSource, timeline, preview, editor, dynamic] = await Promise.all([
    read("../src/i18n/locales/en/messages.json"),
    read("../src/i18n/locales/zh/messages.json"),
    read("../src/pages/rate-card/components/RateCardTimeline.vue"),
    read("../src/pages/rate-card/components/RateCardPreviewPanel.vue"),
    read("../src/pages/rate-card/components/RateCardDraftEditor.vue"),
    read("../src/i18n/dynamic-key-candidates.ts"),
  ]);
  const en = JSON.parse(enSource);
  const zh = JSON.parse(zhSource);
  for (const locale of [en, zh]) {
    assert.equal(Object.keys(locale.rateCardEditPage.draft.issue).length, 18);
    assert.deepEqual(Object.keys(locale.rateCardVersion.phase), [
      "DRAFT",
      "FUTURE",
      "CURRENT",
      "HISTORICAL",
      "CANCELLED",
    ]);
    assert.equal(Object.keys(locale.rateCardPricingIssue).length, 4);
    assert.equal(Object.keys(locale.modelRateCard.state).length, 5);
  }
  assert.match(timeline, /rateCardVersion\.state/);
  assert.match(preview, /rateCardOutcome\.UPSTREAM_SUCCESS/);
  assert.match(preview, /rateCardPricingIssue/);
  assert.match(editor, /rateCardEditPage\.draft\.issue/);
  for (const registry of [
    "rate-card-draft-issue",
    "rate-card-version-state-phase",
    "rate-card-pricing-issue",
    "model-rate-card-state",
  ]) {
    assert.match(dynamic, new RegExp(registry));
  }
});

test("Rate Card and Model actions remain visible and usable in narrow layouts", async () => {
  const [edit, editor, preview, timeline, model, list, cards] = await Promise.all([
    read("../src/pages/rate-card/RateCardEditPage.vue"),
    read("../src/pages/rate-card/components/RateCardDraftEditor.vue"),
    read("../src/pages/rate-card/components/RateCardPreviewPanel.vue"),
    read("../src/pages/rate-card/components/RateCardTimeline.vue"),
    read("../src/pages/model-edit/components/ModelRateCardPanel.vue"),
    read("../src/pages/model/ModelPage.vue"),
    read("../src/pages/model/components/ModelCards.vue"),
  ]);
  for (const source of [edit, editor, preview, timeline, model]) {
    assert.match(source, /flex-col|grid-cols-1/);
    assert.match(source, /sm:/);
  }
  assert.match(list, /ModelCards\s+class="md:hidden"/);
  assert.match(cards, /ModelRateCardStatus/);
  assert.doesNotMatch(model, /hidden\s+sm:block/);
});

test("server preview remains the only displayed pricing result after localization", async () => {
  const [page, preview] = await Promise.all([
    read("../src/pages/rate-card/RateCardEditPage.vue"),
    read("../src/pages/rate-card/components/RateCardPreviewPanel.vue"),
  ]);
  assert.match(page, /store\.runPreview\(request\)/);
  assert.match(preview, /result\.total_amount_picos/);
  assert.doesNotMatch(preview, /\.reduce\(/);
  assert.doesNotMatch(preview, /usage_quantity\s*\*/);
  assert.doesNotMatch(page, /total_amount_picos\s*[+*]/);
});
