import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  buildRateCardEditorSnapshot,
  buildRateCardMetadataSnapshot,
} from "../src/pages/rate-card/composables/rateCardEditState.ts";
import { createEmptyPricingEditor } from "../src/pages/rate-card/composables/pricingProfileEditor.ts";

const read = (path) => readFile(new URL(`../${path}`, import.meta.url), "utf8");

test("Rate Card dirty snapshots compare normalized submitted values", () => {
  const metadata = buildRateCardMetadataSnapshot({
    name: " Shared ",
    description: "  operator policy  ",
  });
  assert.equal(
    metadata,
    buildRateCardMetadataSnapshot({ name: "Shared", description: "operator policy" }),
  );
  assert.notEqual(
    metadata,
    buildRateCardMetadataSnapshot({ name: "Shared 2", description: "operator policy" }),
  );

  const editor = createEmptyPricingEditor("CHAT");
  editor.base.items[0].primaryAmount = "001.000000000000";
  editor.base.items[0].pricingQuantity = "0001000000";
  const baseline = buildRateCardEditorSnapshot(editor);
  const equivalent = structuredClone(editor);
  equivalent.base.items[0].primaryAmount = "1";
  equivalent.base.items[0].pricingQuantity = "1000000";
  equivalent.windows.push({
    selectorKind: "EXPLICIT_DAYS",
    weekdays: [7, 1, 1],
    start: "09:00",
    end: "17:00",
  });
  const reordered = structuredClone(equivalent);
  reordered.windows[0].weekdays = [1, 7];
  assert.equal(buildRateCardEditorSnapshot(equivalent), buildRateCardEditorSnapshot(reordered));

  equivalent.base.items[0].primaryAmount = "2";
  assert.notEqual(buildRateCardEditorSnapshot(equivalent), baseline);
});

test("Rate Card edit page owns independent metadata/editor baselines and preview state", async () => {
  const [page, timeline] = await Promise.all([
    read("src/pages/rate-card/RateCardEditPage.vue"),
    read("src/pages/rate-card/components/RateCardTimeline.vue"),
  ]);
  assert.match(page, /metadataBaseline/);
  assert.match(page, /editorBaseline/);
  assert.match(page, /buildRateCardMetadataSnapshot/);
  assert.match(page, /buildRateCardEditorSnapshot/);
  assert.match(page, /store\.runDetailMutation/);
  assert.match(page, /store\.runPreview/);
  assert.match(page, /onBeforeRouteLeave/);
  assert.match(page, /data-rate-card-current/);
  assert.match(page, /v-if="editorOpen"/);
  assert.match(page, /v-if="previewOpen"/);
  assert.doesNotMatch(page, /watch\(metadata,/);
  assert.doesNotMatch(page, /store\.markUnsavedChanges\(true\)/);
  assert.match(timeline, /futureVersions/);
  assert.match(timeline, /historyVersions/);
  assert.match(timeline, /<Collapsible/);
});
