import test from "node:test";
import assert from "node:assert/strict";
import * as operations from "../src/utils/operationsStatisticsPresentation.ts";
import * as exact from "../src/utils/exactAmounts.ts";
import {personalTokenValue,personalWalletText,personalCacheRatio} from "../src/pages/personalStatisticsPresentation.ts";
const quantity=(sum,known="1",unknown="0")=>({known_sum:sum,known_samples:known,unknown_samples:unknown});
test("current quality ratios keep exact paired denominators and unavailable samples", () => {
  const rate={output_tokens:"7",interval_ms:"125",valid_samples:"2",missing_samples:"0",not_applicable_samples:"1",tokens_per_second:{numerator:"7000",denominator:"125"}};
  assert.equal(operations.outputRateText(rate,"en-US"),"56");
  assert.equal(operations.outputRateText({...rate,output_tokens:"13",interval_ms:"200",tokens_per_second:{numerator:"13000",denominator:"200"}},"en-US"),"65");
  assert.equal(exact.formatRatioPercent("45","300",2),"15.00%");
  assert.equal(operations.outputRateText({...rate,valid_samples:"0"}),null);
  assert.equal(operations.outputRateText({...rate,tokens_per_second:{numerator:"1",denominator:"9007199254740993"}},"en-US"),"<0.01");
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
