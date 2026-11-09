import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { applyProviderCredentialSummary, createProviderCredentialRequestScope, isProviderCredentialRevisionConflict, mapProviderCredentialSummary } from "../src/pages/provider-edit/composables/providerEditState.ts";

const summary = { id: 9, provider_id: 3, credential_form: "API_KEY", key_mask: "saved****mask", revision: 7, description: "label", is_enabled: true, created_at: 100, updated_at: 200 };
test("credential mapping preserves the actual mask and revision and excludes secret fields", () => {
  const input = { ...summary, key_prefix: "forbidden", key_last4: "tail", secret_hmac: "private", secret_ciphertext: [1,2,3] };
  const mapped = mapProviderCredentialSummary(input);
  assert.equal(mapped.key_mask, "saved****mask");
  assert.equal(mapped.revision, 7);
  assert.equal(mapped.created_at, 100);
  for (const field of ["key_prefix", "key_last4", "secret_hmac", "secret_ciphertext"]) assert.equal(Object.hasOwn(mapped, field), false);
  assert.equal(input.key_prefix, "forbidden");
});
test("credential edits use the revision captured when the dialog opens", async () => {
  const component = await readFile(new URL("../src/pages/provider-edit/components/ProviderCredentialList.vue", import.meta.url), "utf8");
  assert.match(component, /metadataExpectedRevision\.value = key\.revision/);
  assert.match(component, /expected_revision: expectedRevision/);
  assert.match(component, /metadataEnabled\.value,\s*metadataExpectedRevision\.value/);
  assert.match(component, /deleteProviderCredential\(providerId, key\.id, key\.revision\)/);
  assert.doesNotMatch(component, /key_prefix|key_last4/);
  const service = await readFile(new URL("../src/services/providers.ts", import.meta.url), "utf8");
  assert.match(service, /data: \{ expected_revision: expectedRevision \}/);
});


test("credential responses cannot cross Providers, overwrite newer revisions or resurrect deleted rows", () => {
  const previous = { ...summary, checkStatus: "success", checkMessage: "Checked" };
  const editor = { id: 3, provider_credentials: [previous] };
  assert.equal(applyProviderCredentialSummary(editor, { ...summary, revision: 6 }), false);
  assert.equal(applyProviderCredentialSummary(editor, { ...summary, provider_id: 4, revision: 10 }), false);
  assert.equal(editor.provider_credentials[0], previous);
  assert.equal(applyProviderCredentialSummary(editor, { ...summary, revision: 8, description: "Saved" }), true);
  assert.equal(editor.provider_credentials[0].revision, 8);
  assert.equal(editor.provider_credentials[0].checkStatus, "success");
  editor.provider_credentials = [];
  assert.equal(applyProviderCredentialSummary(editor, { ...summary, revision: 9 }), false);
  assert.deepEqual(editor.provider_credentials, []);
  assert.equal(applyProviderCredentialSummary(editor, summary, true), true);
});

test("pending credential results become stale across Provider, account or component changes", async () => {
  let providerId = 3, generation = 1;
  const scope = createProviderCredentialRequestScope(() => providerId, () => generation);
  const first = scope.capture(); assert.equal(first(), true);
  providerId = 4; assert.equal(first(), false);
  const second = scope.capture(); generation++;
  assert.equal(second(), false);
  const third = scope.capture(); scope.invalidate();
  assert.equal(third(), false);
  const current = scope.capture(); assert.equal(current(), true);
});


test("credential conflicts stay distinct from Root conflicts and ordinary failures", () => {
  const error = { response: { status: 409, data: { code: 1216, symbol: "PROVIDER_CREDENTIAL_REVISION_CONFLICT" } } };
  assert.equal(isProviderCredentialRevisionConflict(error), true);
  assert.equal(isProviderCredentialRevisionConflict({ response: { ...error.response, data: { code: 1216, symbol: "PROVIDER_REVISION_CONFLICT" } } }), false);
  assert.equal(isProviderCredentialRevisionConflict({ response: { ...error.response, status: 503 } }), false);
  assert.equal(isProviderCredentialRevisionConflict(null), false);
});
