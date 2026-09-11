import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const read = (path) => readFile(new URL(path, import.meta.url), "utf8");

test("Rate Card icon controls have localized accessible names", async () => {
  const editor = await read("../src/pages/rate-card/components/RateCardVersionEditor.vue");
  const iconButtons = editor.match(/<Button\b[^>]*size="icon-sm"[^>]*>/g) ?? [];
  assert.ok(iconButtons.length >= 3);
  for (const button of iconButtons) assert.match(button, /:aria-label=/);
  assert.match(editor, /removeMeter/);
  assert.match(editor, /rateCardEditPage\.editor\.removeWindow/);
  assert.match(editor, /splitCrossMidnightWindow/);
});

test("Rate Card forms connect labels to current Version and preview controls", async () => {
  const [editor, preview, list, create] = await Promise.all([
    read("../src/pages/rate-card/components/RateCardVersionEditor.vue"),
    read("../src/pages/rate-card/components/RateCardPreviewPanel.vue"),
    read("../src/pages/rate-card/RateCardPage.vue"),
    read("../src/pages/rate-card/RateCardNewPage.vue"),
  ]);
  for (const id of [
    "rate-card-effective-from",
    "rate-card-pricing-mode",
    "rate-card-timezone",
  ]) {
    assert.match(editor, new RegExp(`for="${id}"`));
    assert.match(editor, new RegExp(`id="${id}"`));
  }
  assert.match(preview, /for="rate-card-preview-source"/);
  assert.match(preview, /id="rate-card-preview-outcome"/);
  assert.match(list, /id="rate-card-model-kind-filter"/);
  assert.match(list, /id="rate-card-currency"/);
  assert.match(list, /id="rate-card-state-filter"/);
  assert.match(create, /id="rate-card-kind"/);
  assert.match(create, /id="rate-card-currency"/);
});

test("terminal Version, preview, issue, and Model binding terminology is localized", async () => {
  const locales = await Promise.all(
    ["en", "zh"].map((locale) =>
      read(`../src/i18n/locales/${locale}/messages.json`).then(JSON.parse),
    ),
  );
  for (const locale of locales) {
    assert.deepEqual(Object.keys(locale.rateCardVersion.phase), [
      "FUTURE",
      "CURRENT",
      "HISTORICAL",
      "CANCELLED",
    ]);
    assert.equal(Object.keys(locale.rateCardPricingIssue).length, 4);
    assert.equal(Object.keys(locale.modelRateCard.state).length, 5);
    assert.ok(locale.rateCardEditPage.editor.removeMeter);
    assert.ok(locale.rateCardEditPage.editor.removeWindow);
  }
});

test("Rate Card and Model actions remain usable in narrow layouts", async () => {
  const sources = await Promise.all([
    read("../src/pages/rate-card/RateCardEditPage.vue"),
    read("../src/pages/rate-card/components/RateCardVersionEditor.vue"),
    read("../src/pages/rate-card/components/RateCardPreviewPanel.vue"),
    read("../src/pages/rate-card/components/RateCardTimeline.vue"),
    read("../src/pages/model-edit/components/ModelRateCardPanel.vue"),
  ]);
  for (const source of sources) {
    assert.match(source, /flex-col|grid-cols-1/);
    assert.match(source, /sm:/);
  }
});

test("pricing preview is independent from direct Rate Card persistence", async () => {
  const [page, createPage, preview] = await Promise.all([
    read("../src/pages/rate-card/RateCardEditPage.vue"),
    read("../src/pages/rate-card/RateCardNewPage.vue"),
    read("../src/pages/rate-card/components/RateCardPreviewPanel.vue"),
  ]);
  assert.match(page, /store\.runPreview\(\{/);
  assert.match(page, /createRateCardVersion/);
  assert.match(createPage, /createRateCardWithVersion/);
  assert.doesNotMatch(createPage, /previewResult\.value[^\n]*create/);
  assert.match(preview, /result\.total_amount_picos/);
  assert.match(preview, /selectedUsage/);
  assert.doesNotMatch(preview, /total_amount_picos\s*[+*]/);
});
