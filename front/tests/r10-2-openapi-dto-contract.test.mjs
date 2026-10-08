import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const root = new URL("../../", import.meta.url);
const read = (path) => readFileSync(new URL(path, root), "utf8");

test("Manager OpenAPI and frontend DTOs expose current image and User management vocabulary", () => {
  const logicalDoc = read("docs/openapi/manager-logical-model.openapi.yaml");
  const rateDoc = read("docs/openapi/manager-rate-card.openapi.yaml");
  const recordDoc = read("docs/openapi/manager-request-record.openapi.yaml");
  const analysisDoc = read("docs/openapi/manager-cost-analysis.openapi.yaml");
  const statisticsDoc = read("docs/openapi/manager-statistics.openapi.yaml");
  const systemDoc = read("docs/openapi/manager-system.openapi.yaml");
  const userDoc = read("docs/openapi/manager-user.openapi.yaml");
  const userRoutes = read("server/src/controller/user/mod.rs");
  const retiredKeyDoc = read("docs/openapi/manager-api-key.openapi.yaml");
  const retiredCreditDoc = read("docs/openapi/manager-credit-account.openapi.yaml");
  const logicalTypes = read("front/src/services/types/logicalModels.ts");
  const modelTypes = read("front/src/services/types/models.ts");
  const rateTypes = read("front/src/services/types/rateCards.ts");
  const recordTypes = read("front/src/services/types/records.ts");
  const baseStatisticsTypes = read("front/src/services/types/statistics.ts");
  const statisticsTypes=baseStatisticsTypes+read("front/src/services/types/operationsStatistics.ts");
  const dashboardTypes = read("front/src/services/types/dashboard.ts");
  const userTypes = read("front/src/services/types/users.ts");

  for (const document of [logicalDoc, rateDoc, recordDoc, analysisDoc, userDoc]) {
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

  for (const field of [
    "known_source_amount_picos_exact",
    "usd_amount_picos_exact",
    "valuation_amount_picos",
    "valuation_applicable",
    "wallet_debit_enabled",
    "cost_attribution",
    "wallet_debit",
    "valuation_usd",
    "wallet_usd",
    "breakdown_complete",
    "amount_kind",
  ]) {
    assert.match(recordDoc, new RegExp(`\\b${field}\\b`));
    assert.match(recordTypes, new RegExp(`\\b${field}\\b`));
  }

  for (const route of ["context", "resolve-range", "home", "usage", "options"]) {
    assert.match(statisticsDoc, new RegExp(`statistics/${route}`));
  }
  for (const field of [
    "snapshot_revision",
    "snapshot_ms",
    "data_updated_at",
    "pending_projection",
    "allowed_offsets_seconds",
    "quality",
    "current",
    "previous",
    "models",
    "api_key_id",
    "known_usd_picos",
    "wallet",
    "cost",
  ]) {
    assert.match(statisticsDoc, new RegExp(`\\b${field}\\b`));
    assert.match(statisticsTypes, new RegExp(`\\b${field}\\b`));
  }
  assert.match(statisticsDoc, /enum: \[VALUATION, COST, WALLET_DEBIT\]/);
  assert.match(statisticsDoc, /enum: \[BUILDING, LAGGING, READY\]/);
  for (const field of ["user_count", "enabled_user_count"]) {
    assert.match(systemDoc, new RegExp(`\\b${field}\\b`));
    assert.match(dashboardTypes, new RegExp(`\\b${field}\\b`));
  }
  assert.doesNotMatch(systemDoc, /api_key_count|active_api_key_count/);

  for (const route of ["status", "reconciliation/run", "usd-backfill"]) {
    assert.match(analysisDoc, new RegExp(`cost-analysis/${route.replace("/", "\\/")}`));
  }
  assert.doesNotMatch(analysisDoc, /dashboard-period|DashboardPeriod/);
  for (const field of ["projection_mode", "accepting_background_work", "scanned_count", "repaired"]) {
    assert.match(analysisDoc, new RegExp(`\\b${field}\\b`));
  }
  for (const field of ["username", "nickname", "rate_limit_rpm", "max_concurrent_requests", "unknown_exposure_count", "currency_code", "user_id", "api_key"]) {
    assert.match(userDoc, new RegExp(`\\b${field}\\b`));
    assert.match(userTypes, new RegExp(`\\b${field}\\b`));
  }
  for (const route of [
    "/", "/keys/{key_id}/owner", "/{user_id}", "/{user_id}/wallet",
    "/{user_id}/wallet/adjustments", "/{user_id}/plan",
    "/{user_id}/plan/disable", "/{user_id}/keys",
    "/{user_id}/keys/{key_id}", "/{user_id}/keys/{key_id}/rotate",
    "/{user_id}/keys/{key_id}/secret", "/{user_id}/keys/{key_id}/reveal",
    "/{user_id}/keys/{key_id}/revoke",
  ]) {
    assert.ok(userRoutes.includes('"' + route + '"'), "missing runtime route " + route);
    const docPath = route === "/" ? "/api/admin/user" : "/api/admin/user" + route;
    assert.ok(userDoc.includes("  " + docPath + ":"), "missing OpenAPI path " + docPath);
  }
  for (const retiredDoc of [retiredKeyDoc, retiredCreditDoc]) {
    assert.match(retiredDoc, /x-cyder-status: retired/);
    assert.match(retiredDoc, /^paths: \{\}$/m);
  }

  for (const retired of ["model_kind", "usage_meters", "with-version"]) {
    assert.doesNotMatch(`${logicalDoc}\n${rateDoc}\n${recordDoc}\n${analysisDoc}`, new RegExp(`\\b${retired}\\b`));
  }
});
