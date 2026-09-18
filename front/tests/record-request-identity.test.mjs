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
  assert.doesNotMatch(
    source,
    /interface Request(?:ApiKey|Provider|Model|Source|Target|LogicalModel)Snapshot/,
  );
});

test("Provider Credential filter and historical credential labels use the terminal contract", async () => {
  const [types, filters, overview, en, zh] = await Promise.all([
    readSource("src/services/types/records.ts"),
    readSource("src/pages/record/components/RecordFilters.vue"),
    readSource("src/pages/record/components/RecordOverviewPanel.vue"),
    readSource("src/i18n/locales/en/messages.json").then(JSON.parse),
    readSource("src/i18n/locales/zh/messages.json").then(JSON.parse),
  ]);
  assert.match(types, /provider_credential_id\?: number;/);
  assert.match(filters, /filters\.provider_credential_id/);
  assert.match(filters, /providerCredentialIdLabel/);
  assert.doesNotMatch(filters, /providerKeyIdLabel/);
  assert.match(overview, /channel_api\?\.provider_credential/);
  assert.match(overview, /key_prefix[\s\S]*key_last4/);
  assert.doesNotMatch(overview, /providerCredentialId|providerCredentialMask/);
  for (const messages of [en, zh]) {
    assert.ok(messages.recordPage.filter.providerCredentialIdLabel);
    assert.ok(messages.recordPage.detail.fields.providerCredentialId);
    assert.ok(messages.recordPage.detail.fields.providerCredentialMask);
  }
});

test("desktop and mobile record views use canonical request IDs without displaying them as a column", async () => {
  const source = await readSource("src/pages/record/components/RecordTable.vue");
  assert.match(source, /\$emit\('open', record\.identity\.request_id\)/);
  assert.doesNotMatch(source, /\{\{\s*record\.identity\.request_id\s*\}\}/);
  assert.doesNotMatch(source, /record\.id\b/);
});

test("Overview panel shows operator-facing names without internal identities or raw targets", async () => {
  const source = await readSource(
    "src/pages/record/components/RecordOverviewPanel.vue",
  );
  assert.doesNotMatch(source, /record\.identity\.request_id|record\.identity\.client_request_id/);
  assert.doesNotMatch(source, /version_no|version_id/);
  assert.match(source, /record\.api_key\.name/);
  assert.match(source, /record\.target\.provider\.name/);
  assert.match(source, /record\.target\.model\.public_name/);
  assert.doesNotMatch(source, /downstream_request_url/);
  assert.doesNotMatch(source, /request_target|route_id|source\?\.base_url/);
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
