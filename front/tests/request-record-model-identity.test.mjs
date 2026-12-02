import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { buildRecordModelIdentity } from "../src/pages/record/composables/recordModelIdentity.ts";

const ROOT = new URL("../", import.meta.url);
const read = (path) => readFile(new URL(path, ROOT), "utf8");

test("request identity exposes logical, physical, and differing upstream models only", () => {
  assert.deepEqual(
    buildRecordModelIdentity({
      logical_model_name: "team-alias",
      physical_model_name: "gpt-4o",
      upstream_model_name: "vendor/gpt-4o-2024",
    }),
    {
      logicalModelName: "team-alias",
      physicalModelName: "gpt-4o",
      upstreamModelName: "vendor/gpt-4o-2024",
      hasDetails: true,
    },
  );
  assert.deepEqual(
    buildRecordModelIdentity({
      logical_model_name: null,
      physical_model_name: "gpt-4o",
      upstream_model_name: "gpt-4o",
    }),
    {
      logicalModelName: null,
      physicalModelName: "gpt-4o",
      upstreamModelName: null,
      hasDetails: false,
    },
  );
  assert.deepEqual(
    buildRecordModelIdentity({
      logical_model_name: null,
      physical_model_name: "gpt-4o",
      upstream_model_name: " vendor/gpt-4o ",
    }),
    {
      logicalModelName: null,
      physicalModelName: "gpt-4o",
      upstreamModelName: "vendor/gpt-4o",
      hasDetails: true,
    },
  );
  assert.deepEqual(
    buildRecordModelIdentity({
      logical_model_name: "team-alias",
      physical_model_name: null,
      upstream_model_name: null,
    }),
    {
      logicalModelName: "team-alias",
      physicalModelName: null,
      upstreamModelName: null,
      hasDetails: true,
    },
  );
  assert.equal(
    buildRecordModelIdentity({
      logical_model_name: " ",
      physical_model_name: null,
      upstream_model_name: null,
    }).hasDetails,
    false,
  );
});

test("request list model column drops the request id and preserves known zero usage", async () => {
  const [table, hint, types] = await Promise.all([
    read("src/pages/record/components/RecordTable.vue"),
    read("src/pages/record/components/RecordModelIdentityHint.vue"),
    read("src/services/types/records.ts"),
  ]);

  assert.doesNotMatch(table, /record\.request_id \}\}/);
  assert.match(table, /<RecordModelIdentityHint :record="record"/);
  assert.match(hint, /buildRecordModelIdentity/);
  assert.match(hint, /identity\.hasDetails/);
  assert.match(hint, /recordPage\.table\.logicalModel/);
  assert.match(hint, /recordPage\.table\.physicalModel/);
  assert.match(hint, /recordPage\.table\.upstreamModel/);
  assert.doesNotMatch(table, /usageState\(record\)/);
  assert.doesNotMatch(table, /\.filter\(\(item\) => BigInt\(item\.value\) > 0n\)/);
  assert.doesNotMatch(table, /record\.upstream_reported_model/);
  assert.match(hint, /@click\.stop/);
  assert.match(hint, /@keydown\.stop/);

  for (const field of [
    "logical_model_name",
    "physical_model_name",
    "upstream_model_name",
  ]) {
    assert.match(types, new RegExp(`\\b${field}\\b`));
  }
});

import { buildRecordUsageMetrics, calculateRecordCacheRate } from "../src/pages/record/composables/recordListPresentation.ts";
import { formatNumberValue } from "../src/utils/number.ts";

test("native wide record quantities retain every digit in list and detailed formatting", () => {
  const metrics = buildRecordUsageMetrics({known_input_tokens:null,known_output_tokens:"9223372036854775797",known_input_images:"9223372036854775808",known_output_images:null,known_token_lower_bound:null});
  assert.deepEqual(metrics,[{key:"outputTokens",value:"9223372036854775797"},{key:"inputImages",value:"9223372036854775808"}]);
  assert.equal(formatNumberValue(BigInt(metrics[1].value),undefined,"en"),"9,223,372,036,854,775,808");
  assert.equal(calculateRecordCacheRate("4503599627370496","9007199254740992"),0.5);
});
