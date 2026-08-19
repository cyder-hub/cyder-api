import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("RequestRecord contracts expose nested canonical and caller identities without record_id", async () => {
  const source = await readSource("src/services/types/records.ts");
  assert.match(source, /identity:\s*\{/);
  assert.match(source, /request_id:\s*string;/);
  assert.match(source, /client_request_id:\s*string\s*\|\s*null;/);
  assert.doesNotMatch(source, /\brecord_id:/);
  assert.doesNotMatch(source, /\bid:\s*number;\s*\n\s*request_id:/);
});

test("desktop and mobile record views open by canonical request ID", async () => {
  const source = await readSource("src/pages/record/components/RecordTable.vue");
  assert.match(source, /break-all[\s\S]*record\.identity\.request_id/);
  assert.match(source, /truncate font-mono[\s\S]*record\.identity\.request_id/);
  assert.match(source, /emit\('open', record\.identity\.request_id\)/);
  assert.doesNotMatch(source, /record\.id\b/);
});

test("Overview Drawer copies request, caller, and URL evidence", async () => {
  const source = await readSource(
    "src/pages/record/components/RecordOverviewDrawer.vue",
  );
  assert.match(source, /record\.identity\.request_id/);
  assert.match(source, /record\.identity\.client_request_id/);
  assert.match(source, /downstream_request_url/);
  assert.match(source, /upstream_request_url/);
  assert.match(source, /source\?\.base_url/);
  assert.match(source, /await copyText\(content\)/);
  assert.doesNotMatch(source, /Record ID|record\.id\b/);
});

test("record identity and copy labels exist in both locales", async () => {
  const locales = await Promise.all(
    ["en", "zh"].map((locale) =>
      readSource(`src/i18n/locales/${locale}/messages.json`).then(JSON.parse),
    ),
  );
  for (const messages of locales) {
    assert.ok(messages.recordPage.filter.requestIdLabel);
    assert.ok(messages.recordPage.detail.fields.requestId);
    assert.ok(messages.recordPage.detail.fields.clientRequestId);
    assert.ok(messages.recordPage.detail.copySuccess);
    assert.ok(messages.recordPage.detail.copyFailed);
  }
});
