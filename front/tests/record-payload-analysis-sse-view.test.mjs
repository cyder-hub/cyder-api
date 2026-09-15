import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("SSE output uses collapsed one-line rows with bounded expandable fields", async () => {
  const [row, result, en, zh] = await Promise.all([
    readSource("src/pages/record/components/payload/SseEventRow.vue"),
    readSource("src/pages/record/components/payload/PayloadAnalysisResult.vue"),
    readSource("src/i18n/locales/en/messages.json"),
    readSource("src/i18n/locales/zh/messages.json"),
  ]);

  assert.match(row, /<Collapsible[\s\S]*v-model:open="open"/);
  assert.match(row, /data-sse-event-summary/);
  assert.match(row, /data-sse-event-expanded/);
  assert.match(row, /event\.event !== null/);
  assert.match(row, /event\.id !== null/);
  assert.match(row, /previewOnly/);
  assert.match(row, /emit\('copy', event\.data, 'data'\)/);
  assert.match(row, /rawApplicationByteRange/);
  assert.match(row, /event\.retry !== null/);
  assert.doesNotMatch(row, /\|\|\s*["']\/["']/);

  assert.match(result, /<SseEventRow/);
  assert.match(result, /sseItems\(stage\)/);
  assert.match(result, /stage\.eofTail/);
  assert.match(result, /truncatedPreview\(stage\.eofTail\.preview\)/);
  assert.match(result, /v-if="itemCount > visibleCount"/);
  assert.doesNotMatch(result, /v-for="field in \['event', 'id', 'data'\]/);

  for (const locale of [en, zh]) {
    assert.match(locale, /"sse":\s*\{[\s\S]*"previewOnly"/);
    assert.match(locale, /"range":\s*"[^"]*\{start\}/);
  }
});
