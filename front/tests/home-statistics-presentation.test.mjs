import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { buildHomeMetrics } from "../src/pages/dashboard/composables/homePresentation.ts";

test("home resource display uses User roots rather than Key count", async () => {
  const source = await readFile(new URL("../src/pages/dashboard/components/DashboardHomeOverview.vue", import.meta.url), "utf8");
  assert.match(source, /data\.resources\.users/);
  assert.match(source, /data\.resources\.enabled_users/);
  assert.doesNotMatch(source, /data\.resources\.api_keys/);
});

const quantity = (known_sum, known_samples = 1, unknown_samples = 0) => ({
  known_sum, known_samples: String(known_samples), unknown_samples: String(unknown_samples),
});
const token = (uncached, write, read, output) => {
  const sum = values => ({known_sum:values.reduce((n,q)=>n+BigInt(q.known_sum),0n).toString(),known_samples:values.some(q=>BigInt(q.known_samples)>0n)?"1":"0",unknown_samples:values.some(q=>BigInt(q.unknown_samples)>0n)?"1":"0"});
  const input=sum([uncached,write,read]);
  return { input_tokens:input, output_tokens:output, cache_read_input_tokens:read, known_token_lower_bound:sum([input,output]), cache_ratio:{read_tokens:read.known_sum,total_input_tokens:input.known_sum,valid_samples:BigInt(input.known_sum)>0n?"1":"0"} };
};

function page() {
  const tokens = token(quantity("10"), quantity("40"), quantity("50"), quantity("20"));
  const money = {
    source_picos:{USD:"1000000000000"},
    known_usd_picos: "1000000000000", usd_value_picos: "1000000000000",
    known_usd_components: "1", unknown_amount_components: "1", complete: false,
  };
  return {
    lifetime: {
      request_count: "100",
      input_sum: "9007199254741083", cache_ratio_valid_count: "1",
      output_sum: "20", cache_ratio_read_sum: "200", cache_ratio_input_sum: "400",
    },
    metric:"VALUATION",view:"REQUEST",include_usage_details:false,
    current:{
      totals:{requests:{total:"2",success:"2",error:"0",cancelled:"0"},usage:tokens,valuation:money,cost:money,quality:{ttft:{sum_ms:"100",valid_samples:2}}},
      trend:[
        {totals:{requests:{total:"2",success:"2",error:"0",cancelled:"0"},usage:tokens,valuation:money,cost:money}},
        {totals:{requests:{total:"0",success:"0",error:"0",cancelled:"0"},usage:token(quantity("0",0,1),quantity("0",0,1),quantity("0",0,1),quantity("0",0,1)),valuation:{...money,usd_value_picos:null},cost:{...money,usd_value_picos:null}}},
      ],
    },
  };
}

test("home cards use one additive token denominator, retained lifetime, and partial money", () => {
  const values = buildHomeMetrics(page());
  assert.equal(values.todayRequests, "2");
  assert.equal(values.lifetimeRequests, "100");
  assert.equal(values.todayKnownInput, "100");
  assert.equal(values.todayKnownTotal, "120");
  assert.equal(values.todayCacheHit, "50.0%");
  assert.equal(values.lifetimeCacheHit, "50.0%");
  assert.equal(values.lifetimeInput, "9007199254741083");
  assert.equal(values.knownUsd, "1000000000000");
  assert.equal(values.moneyState, "PARTIAL");
  assert.deepEqual(values.sourceAmounts, [{ currency: "USD", picos: "1000000000000" }]);
  assert.deepEqual(values.requestSpark, [2, 0]);
  assert.deepEqual(values.tokenSpark, [120, null]);
  assert.deepEqual(values.moneySpark, [1, null]);
  assert.deepEqual(values.cacheSpark, [50, null]);
});

test("switching amount metric changes only amount presentation inputs", () => {
  const valuation = page();
  const cost = structuredClone(valuation);
  cost.metric = "COST";
  cost.current.totals.cost.known_usd_picos = "0";
  cost.current.totals.cost.known_usd_components = "0";
  cost.current.totals.cost.complete = false;
  cost.current.totals.cost.source_picos = {};
  const before = buildHomeMetrics(valuation);
  const after = buildHomeMetrics(cost);
  assert.equal(after.knownUsd, null);
  assert.deepEqual(after.sourceAmounts, []);
  for (const field of ["todayRequests", "todayKnownInput", "todayKnownTotal", "todayCacheHit", "lifetimeInput", "lifetimeCacheHit", "requestSpark", "tokenSpark", "cacheSpark"]) {
    assert.deepEqual(after[field], before[field], field);
  }
});

test("home token card input and output use their own sample coverage", () => {
  const data = page();
  data.current.totals.usage = token(quantity("0", 0, 1), quantity("0", 0, 0), quantity("0", 0, 0), quantity("5"));
  const unavailableInput = buildHomeMetrics(data);
  assert.equal(unavailableInput.todayKnownInput, null);
  assert.equal(unavailableInput.todayKnownOutput, "5");
  assert.equal(unavailableInput.todayKnownTotal, "5");
  assert.equal(unavailableInput.tokenPartial, true);

  data.current.totals.usage = token(quantity("3", 1, 1), quantity("0", 0, 0), quantity("0", 0, 0), quantity("0", 0, 1));
  const partialInput = buildHomeMetrics(data);
  assert.equal(partialInput.todayKnownInput, "3");
  assert.equal(partialInput.todayInputPartial, true);
  assert.equal(partialInput.todayKnownOutput, null);
  assert.equal(partialInput.todayOutputPartial, false);
});
