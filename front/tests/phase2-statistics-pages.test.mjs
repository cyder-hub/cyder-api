import test from "node:test";
import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import * as operations from "../src/utils/operationsStatisticsPresentation.ts";
import * as exact from "../src/utils/exactAmounts.ts";
import {personalTokenValue,personalWalletText,personalCacheRatio} from "../src/pages/personalStatisticsPresentation.ts";
const golden=JSON.parse(await readFile(new URL("./fixtures/phase2-statistics-quality.json",import.meta.url),"utf8"));
const quantity=(sum,known="1",unknown="0")=>({known_sum:sum,known_samples:known,unknown_samples:unknown});
// The frozen quality oracle remains relevant to personal ratios. Native admin page,
// state, amounts and chart coverage lives in admin-statistics-*.test.mjs.
test("paired database quality oracle supplies two aggregate ratios and one paired cache denominator", () => {
  assert.equal(operations.outputRateText(golden.generation_output_rate,"en-US"),"57.14");
  assert.equal(operations.outputRateText(golden.end_to_end_output_rate,"en-US"),"60");
  assert.equal(exact.formatRatioPercent(golden.cache_ratio.read_tokens,golden.cache_ratio.total_input_tokens,2),"13.33%");
  assert.equal(golden.generation_output_rate.valid_samples,"1");assert.equal(golden.end_to_end_output_rate.valid_samples,"3");
  assert.equal(golden.generation_output_rate.not_applicable_samples,"2");assert.equal(golden.end_to_end_output_rate.not_applicable_samples,"0");
  assert.equal(operations.outputRateText({...golden.generation_output_rate,valid_samples:"0"}),null);
  assert.equal(operations.outputRateText({...golden.generation_output_rate,tokens_per_second:{numerator:"1",denominator:"9007199254740993"}},"en-US"),"<0.01");
});

test("personal totals retain authoritative wide Token values, exact known zero and paired cache samples", () => {
  const tokens={...quantity("18446744073709551614"),partial_samples:"1"};
  assert.deepEqual(personalTokenValue(tokens,"1",true),{value:"18446744073709551614",partial:true});
  assert.equal(exact.formatTokenCount(tokens.known_sum,"en-US"),"18,446,744.074 T");
  const wallet={currency:"CNY",state:"KNOWN",known_debit_picos:"0",complete_debit_picos:"0",known_requests:"1",unknown_requests:"0",partial_requests:"0"};
  assert.equal(personalWalletText(wallet,true,"unknown"),"CNY 0.000");
  assert.equal(personalCacheRatio({read_tokens:"0",total_input_tokens:"100",valid_samples:"1"},true),"0.0%");
  assert.equal(personalWalletText({...wallet,state:"UNKNOWN",complete_debit_picos:null},true,"unknown"),"CNY unknown");
});
