import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  DEFAULT_RECORD_FILTERS,
  buildRecordListParams,
  mergeRecordFiltersIntoQuery,
  parseRecordRouteState,
} from "../src/pages/record/composables/useRecordQuery.ts";
import { presentRequestIdentity } from "../src/pages/record/composables/requestIdentityPresentation.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

const requested = (overrides = {}) => ({
  namespace: "LOGICAL",
  variant: "BASE",
  full_name: "stable-chat",
  base_name: "stable-chat",
  suffix: null,
  ...overrides,
});

const logical = (overrides = {}) => ({
  id: 41,
  version_id: 411,
  version_no: 7,
  public_name: "stable-chat",
  exists: true,
  ...overrides,
});

test("three Logical request filters round-trip through URL/API and reset the cursor", () => {
  const route = {
    logical_model_id: "41",
    requested_model_namespace: "LOGICAL",
    requested_model_variant: "SUFFIX",
    cursor: "old-cursor",
    unrelated: "kept",
  };
  const parsed = parseRecordRouteState(route);
  assert.equal(parsed.filters.logical_model_id, "41");
  assert.equal(parsed.filters.requested_model_namespace, "LOGICAL");
  assert.equal(parsed.filters.requested_model_variant, "SUFFIX");

  const params = buildRecordListParams(parsed.filters, parsed.cursor);
  assert.equal(params.logical_model_id, 41);
  assert.equal(params.requested_model_namespace, "LOGICAL");
  assert.equal(params.requested_model_variant, "SUFFIX");
  assert.equal(params.cursor, "old-cursor");

  const nextFilters = {
    ...parsed.filters,
    requested_model_variant: "BASE",
  };
  const replaced = mergeRecordFiltersIntoQuery(route, nextFilters);
  assert.equal(replaced.cursor, undefined);
  assert.equal(replaced.logical_model_id, "41");
  assert.equal(replaced.requested_model_namespace, "LOGICAL");
  assert.equal(replaced.requested_model_variant, "BASE");
  assert.equal(replaced.unrelated, "kept");

  assert.equal(
    parseRecordRouteState(replaced).filters.requested_model_variant,
    "BASE",
  );
  assert.equal(
    parseRecordRouteState(route).filters.requested_model_variant,
    "SUFFIX",
  );
});

test("invalid Logical filter values fail closed instead of entering request params", () => {
  const parsed = parseRecordRouteState({
    logical_model_id: "0",
    requested_model_namespace: "logical",
    requested_model_variant: "DERIVED",
  });
  assert.equal(parsed.filters.logical_model_id, "");
  assert.equal(parsed.filters.requested_model_namespace, "ALL");
  assert.equal(parsed.filters.requested_model_variant, "ALL");
  assert.equal(buildRecordListParams(parsed.filters).logical_model_id, undefined);
  assert.deepEqual(
    {
      logical_model_id: DEFAULT_RECORD_FILTERS.logical_model_id,
      requested_model_namespace: DEFAULT_RECORD_FILTERS.requested_model_namespace,
      requested_model_variant: DEFAULT_RECORD_FILTERS.requested_model_variant,
    },
    {
      logical_model_id: "",
      requested_model_namespace: "ALL",
      requested_model_variant: "ALL",
    },
  );
});

test("request identity presentation covers current, deleted, unresolved, direct suffix, and unknown", () => {
  assert.equal(presentRequestIdentity(requested(), logical()).state, "LOGICAL_CURRENT");
  assert.equal(
    presentRequestIdentity(requested(), logical({ exists: false })).state,
    "LOGICAL_DELETED",
  );
  assert.equal(presentRequestIdentity(requested(), null).state, "LOGICAL_UNRESOLVED");

  const directSuffix = presentRequestIdentity(
    requested({
      namespace: "DIRECT",
      variant: "SUFFIX",
      full_name: "physical-chat-fast",
      base_name: "physical-chat",
      suffix: "fast",
    }),
    null,
  );
  assert.equal(directSuffix.state, "DIRECT");
  assert.equal(directSuffix.suffix, "fast");

  assert.equal(
    presentRequestIdentity(
      requested({
        namespace: "UNKNOWN",
        variant: "UNKNOWN",
        full_name: null,
        base_name: null,
      }),
      null,
    ).state,
    "UNKNOWN",
  );
});

test("list and detail use the same immutable identity presenter and keep physical target separate", async () => {
  const [types, filters, table, overview, page] = await Promise.all([
    readSource("src/services/types/records.ts"),
    readSource("src/pages/record/components/RecordFilters.vue"),
    readSource("src/pages/record/components/RecordTable.vue"),
    readSource("src/pages/record/components/RecordOverviewPanel.vue"),
    readSource("src/pages/record/RecordPage.vue"),
  ]);

  assert.match(types, /requested_model: RequestedModelIdentity/);
  assert.match(types, /logical_model: HistoricalLogicalModel \| null/);
  assert.doesNotMatch(
    types,
    /\b(?:requested_model_name|base_requested_model_name|resolved_patch_suffix):/,
  );
  assert.match(filters, /logical_model_id/);
  assert.match(filters, /requested_model_namespace/);
  assert.match(filters, /requested_model_variant/);
  assert.match(filters, /logicalIdentityFilterChips/);
  assert.match(page, /removeAppliedFilter/);
  assert.match(page, /mergeRecordFiltersIntoQuery/);
  assert.match(table, /presentRequestIdentity\(record\.requested_model, record\.logical_model\)/);
  assert.match(overview, /presentRequestIdentity/);
  assert.match(table, /record\.target\.model\.public_name/);
  assert.match(table, /record\.target\s*\?/);
  assert.match(overview, /target\.provider\.name/);
  assert.match(overview, /target\.model\.public_name/);
  assert.match(overview, /target\.source/);
  assert.match(overview, /if \(!target\) return null/);
  assert.match(overview, /targetMissingReason = computed\(\(\) => missingReason\("materialize"\)\)/);
  assert.match(overview, /v-if="record\.logical_model\?\.exists"/);
  assert.match(overview, /recordPage\.identity\.deletedReadOnly/);
  assert.match(overview, /recordPage\.identity\.unresolvedReadOnly/);
});

test("early failure and identity state copy is explicit in both locales", async () => {
  const [en, zh] = await Promise.all([
    readSource("src/i18n/locales/en/messages.json").then(JSON.parse),
    readSource("src/i18n/locales/zh/messages.json").then(JSON.parse),
  ]);
  for (const messages of [en, zh]) {
    assert.ok(messages.recordPage.value.notFormedAtStage);
    assert.ok(messages.recordPage.detail.sections.requestIdentity);
    assert.ok(messages.recordPage.detail.fields.logicalRevision);
    assert.ok(messages.recordPage.identity.states.LOGICAL_CURRENT);
    assert.ok(messages.recordPage.identity.states.LOGICAL_DELETED);
    assert.ok(messages.recordPage.identity.states.LOGICAL_UNRESOLVED);
    assert.ok(messages.recordPage.identity.states.DIRECT);
    assert.ok(messages.recordPage.identity.states.UNKNOWN);
    assert.ok(messages.recordPage.identity.deletedSnapshot);
  }
});
