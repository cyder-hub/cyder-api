import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const root = new URL("../../", import.meta.url);
const read = (path) => readFileSync(new URL(path, root), "utf8");

test("R10.2 Manager OpenAPI and frontend DTOs expose the same current image management vocabulary", () => {
  const logicalDoc = read("docs/openapi/manager-logical-model.openapi.yaml");
  const rateDoc = read("docs/openapi/manager-rate-card.openapi.yaml");
  const recordDoc = read("docs/openapi/manager-request-record.openapi.yaml");
  const analysisDoc = read("docs/openapi/manager-cost-analysis.openapi.yaml");
  const creditDoc = read("docs/openapi/manager-credit-account.openapi.yaml");
  const logicalTypes = read("front/src/services/types/logicalModels.ts");
  const modelTypes = read("front/src/services/types/models.ts");
  const rateTypes = read("front/src/services/types/rateCards.ts");
  const recordTypes = read("front/src/services/types/records.ts");
  const creditTypes = read("front/src/services/types/creditAccounts.ts");

  for (const document of [logicalDoc, rateDoc, recordDoc, analysisDoc, creditDoc]) {
    assert.match(document, /^openapi: 3\.1\.0/m);
    assert.match(document, /managerAccessToken/);
    assert.match(document, /no-store/);
  }

  for (const capability of [
    "CONVERSATION",
    "IMAGE_GENERATION",
    "IMAGE_EDIT",
    "EMBEDDING",
    "RERANK",
    "COUNT_TOKENS",
    "CONVERSATION_IMAGE_OUTPUT",
    "HOSTED_IMAGE_TOOL",
  ]) {
    assert.match(logicalDoc, new RegExp(`\\b${capability}\\b`));
    assert.match(modelTypes, new RegExp(`"${capability}"`));
  }
  for (const field of [
    "target_model_id",
    "capability_policy",
    "effective_capabilities",
    "operations",
  ]) {
    assert.match(logicalDoc, new RegExp(`\\b${field}\\b`));
    assert.match(logicalTypes, new RegExp(`\\b${field}\\b`));
  }

  for (const value of ["scene", "pricing_schema_version", "SPEC_TABLE", "unmatched_spec_default_price"]) {
    assert.match(rateDoc, new RegExp(`\\b${value}\\b`));
    assert.match(rateTypes, new RegExp(`\\b${value}\\b`));
  }
  assert.match(rateDoc, /pricing_schema_version: \{ type: integer, const: 3 \}/);
  assert.match(rateDoc, /pricing_schema_version: \{ type: integer, enum: \[2, 3\] \}/);

  for (const field of [
    "usage_quantities",
    "image_results",
    "cost_components",
    "cost_lines",
    "unit_amount_picos",
    "credit_settlement",
    "diagnostics_schema_version",
    "artifact_schema_version",
    "requested_model_name",
    "logical_model_name",
    "physical_model_name",
    "upstream_model_name",
  ]) {
    assert.match(recordDoc, new RegExp(`\\b${field}\\b`));
    assert.match(recordTypes, new RegExp(`\\b${field}\\b`));
  }
  assert.match(recordDoc, /diagnostics_schema_version: \{ type: integer, const: 17 \}/);
  assert.match(recordDoc, /artifact_schema_version: \{ type: integer, const: 4 \}/);

  for (const route of ["status", "dashboard-period", "reconciliation/run", "usd-backfill"]) {
    assert.match(analysisDoc, new RegExp(`cost-analysis/${route.replace("/", "\\/")}`));
  }
  for (const field of ["usage_evidence", "original_costs", "token_cache_read", "provider_id", "api_key_id"]) {
    assert.match(analysisDoc, new RegExp(`\\b${field}\\b`));
  }
  for (const field of ["unknown_exposure_count", "currency_code", "replenishment_plan"]) {
    assert.match(creditDoc, new RegExp(`\\b${field}\\b`));
    assert.match(creditTypes, new RegExp(`\\b${field}\\b`));
  }

  for (const retired of ["model_kind", "usage_meters", "with-version"]) {
    assert.doesNotMatch(`${logicalDoc}\n${rateDoc}\n${recordDoc}\n${analysisDoc}`, new RegExp(`\\b${retired}\\b`));
  }
});
