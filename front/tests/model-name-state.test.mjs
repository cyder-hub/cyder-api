import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { hydrateModelNames, modelCallingName, modelNameError, normalizedModelNames, setCustomCallName, setMainModelName } from "../src/pages/model-edit/composables/modelNameState.ts";

test("same names collapse and divergent retained names hydrate without changing either value", () => {
  const same=hydrateModelNames({public_name:"org/model",upstream_model_name:"org/model"});
  assert.equal(same.custom_call_name,false);
  const different=hydrateModelNames({public_name:"public",upstream_model_name:"org/model"});
  assert.equal(different.custom_call_name,true);
  assert.deepEqual(normalizedModelNames(different),{public_name:"public",upstream_model_name:"org/model"});
  assert.equal(modelCallingName("channel",different),"channel/public");
});

test("one field follows the upstream name; enabling custom mode retains explicit validation until names differ", () => {
  const empty=hydrateModelNames({public_name:"",upstream_model_name:""});
  const named=setMainModelName(empty," org/model-v2 ");
  assert.deepEqual(normalizedModelNames(named),{public_name:"org/model-v2",upstream_model_name:"org/model-v2"});
  assert.equal(modelNameError(named),null);
  const custom=setCustomCallName(named,true);
  assert.equal(modelNameError(custom),"customNameMustDiffer");
  custom.public_name=" local-name ";
  const changed=setMainModelName(custom,"org/model-v3");
  assert.equal(changed.public_name," local-name ");
  assert.equal(modelCallingName("p",changed),"p/local-name");
  assert.equal(modelNameError(changed),null);
  const collapsed=setCustomCallName(changed,false);
  assert.deepEqual(normalizedModelNames(collapsed),{public_name:"org/model-v3",upstream_model_name:"org/model-v3"});
  assert.equal(modelCallingName("p",collapsed),"p/org/model-v3");
  assert.equal(changed.custom_call_name,true,"state transitions must not mutate prior drafts");
});

test("names reject empty and control text, preserve slashes/case and count Unicode scalar lengths at both limits", () => {
  const custom=(upstream,publicName)=>hydrateModelNames({upstream_model_name:upstream,public_name:publicName});
  assert.equal(modelNameError(custom(" ","Public")),"required");
  assert.equal(modelNameError(custom("Org/Model"," \n ")),"required");
  assert.equal(modelNameError(custom("Org/Model","org/model")),null);
  assert.equal(modelNameError(custom("bad\u0000name","Public")),"invalidCharacters");
  assert.equal(modelNameError(custom("Org/Model","bad\u0085name")),"invalidCharacters");
  const long="😀".repeat(255);
  assert.equal(modelNameError(custom(long,long)),null);
  assert.equal(modelNameError(custom(long+"😀",long+"😀")),"publicTooLong");
  assert.equal(modelNameError(custom("😀".repeat(1024),"public")),null);
  assert.equal(modelNameError(custom("😀".repeat(1025),"public")),"upstreamTooLong");
  assert.equal(modelNameError({...custom("Name","Name"),custom_call_name:true}),"customNameMustDiffer");
  assert.deepEqual(normalizedModelNames(custom(" Org/Model "," LocalAlias ")),{public_name:"LocalAlias",upstream_model_name:"Org/Model"});
});

test("create, edit sheet and standalone edit share state; save emits explicit names without a persisted mode", async () => {
  const [create,edit,form,sheet,page,provider]=await Promise.all([
    "../src/pages/model-edit/components/ModelCreateSheet.vue",
    "../src/pages/model-edit/composables/useModelEdit.ts",
    "../src/pages/model-edit/components/ModelBaseInfoForm.vue",
    "../src/pages/model-edit/components/ModelEditSheet.vue",
    "../src/pages/model-edit/ModelEditPage.vue",
    "../src/pages/provider-edit/components/ProviderModelList.vue",
  ].map(path=>readFile(new URL(path,import.meta.url),"utf8")));
  for(const source of [create,edit]) {
    assert.match(source,/hydrateModelNames/);
    assert.match(source,/modelNameError/);
    assert.match(source,/\.\.\.normalizedModelNames/);
    assert.doesNotMatch(source,/upstream_model_name\.trim\(\)\s*\|\|/);
  }
  assert.match(form,/v-if="editingData.custom_call_name"/);
  assert.match(form,/setMainModelName/);
  assert.match(form,/setCustomCallName/);
  assert.match(form,/modelCallingName\(providerKey, editingData\)/);
  assert.doesNotMatch(form,/\.save\(|updateModel|createModel/);
  for(const source of [create,sheet,page,provider]) assert.match(source,/:provider-key=/);
  assert.deepEqual(Object.keys(normalizedModelNames(hydrateModelNames({public_name:"a",upstream_model_name:"a"}))).sort(),["public_name","upstream_model_name"]);
});


test("model committed receipts require a closed server failure and valid saved identity", async () => {
  const { modelCommittedReceipt } = await import("../src/pages/model-edit/composables/modelCommittedReceipt.ts");
  const error = (receipt, overrides = {}) => ({ response: { status: 503, data: { code: 1202, symbol: "RUNTIME_SYNC_FAILED", committed: true, resource: { type: "MODEL", receipt }, ...overrides } } });
  const receipt = { resource_kind: "model", resource_id: 123, revision: 2 };
  assert.deepEqual(modelCommittedReceipt(error(receipt)), receipt);
  for (const bad of [{ ...receipt, resource_id: 0 }, { ...receipt, revision: -1 }, { ...receipt, resource_kind: "provider" }, { ...receipt, resource_id: Number.MAX_SAFE_INTEGER + 1 }, { resource_kind: "model", resource_id: 123 }]) {
    assert.equal(modelCommittedReceipt(error(bad)), null);
  }
  for (const overrides of [{ committed: false }, { symbol: "unknown" }, { code: 500 }, { resource: { type: "PROVIDER", receipt } }]) {
    assert.equal(modelCommittedReceipt(error(receipt, overrides)), null);
  }
  assert.equal(modelCommittedReceipt({ response: { status: 400, data: error(receipt).response.data } }), null);
  assert.equal(modelCommittedReceipt(new Error("saved")), null);
});
