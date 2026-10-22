import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { buildRateCardEditorSnapshot } from "../src/pages/rate-card/composables/rateCardEditState.ts";
import { createEmptyPricingV5Editor } from "../src/pages/rate-card/composables/pricingProfileV5Editor.ts";
const read = (path) => readFile(new URL(`../${path}`, import.meta.url), "utf8");

test("Rate Card dirty snapshot is stable for cloned state and notices both active and retained drafts", () => {
  const editor = createEmptyPricingV5Editor("IMAGE_GENERATION");
  const image = editor.base.items.find(
    (item) => item.selectorId === "image_final",
  );
  image.flatPrimaryAmount = "1";
  image.specRows[0].width = "1024";
  image.specRows[0].height = "1024";
  image.specRows[0].primaryAmount = "2";
  const baseline = buildRateCardEditorSnapshot(editor);
  assert.equal(buildRateCardEditorSnapshot(structuredClone(editor)), baseline);
  image.mode = "SPEC_TABLE";
  assert.notEqual(buildRateCardEditorSnapshot(editor), baseline);
  image.mode = "FLAT";
  assert.equal(
    buildRateCardEditorSnapshot(editor),
    baseline,
    "switching back must recover the retained draft exactly",
  );
  image.specRows[0].primaryAmount = "3";
  assert.notEqual(
    buildRateCardEditorSnapshot(editor),
    baseline,
    "inactive SPEC_TABLE drafts remain part of unsaved state",
  );
});

test("Rate Card edit page owns one Version baseline, cancellation, preview, and route-leave guard", async () => {
  const [page, timeline] = await Promise.all([
    read("src/pages/rate-card/RateCardEditPage.vue"),
    read("src/pages/rate-card/components/RateCardTimeline.vue"),
  ]);
  assert.match(page, /baseline/);
  assert.match(page, /buildRateCardEditorSnapshot/);
  assert.match(page, /store\.runDetailMutation/);
  assert.match(page, /createRateCardVersion/);
  assert.match(page, /cancelRateCardVersion/);
  assert.match(page, /onBeforeRouteLeave/);
  assert.match(page, /data-rate-card-current/);
  assert.match(page, /v-if="editorOpen && editor"/);
  assert.match(page, /previewPayload/);
  assert.doesNotMatch(page, /updateRateCard|archiveRateCard|deleteRateCard/);
  assert.match(timeline, /rateCardVersionProjections/);
  assert.match(timeline, /<Collapsible/);
});
