import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { presentAllowanceMetric, allowanceErrorKey, allowanceCategoryKey, allowanceStatusKey, allowanceAvailabilityKey, allowanceAggregationKey, supportsAllowanceQuery, allowanceDetailSections } from '../src/pages/provider/composables/providerAllowancePresentation.ts';
const money = value => ({metric_id:'wallet',scope:'ACCOUNT',kind:'MONEY',state:'AVAILABLE',data:{currency:'USD',remaining:value,categories:[]},error:null});
const point = value => ({metric_id:'credits',scope:'KEY',kind:'POINTS',state:'AVAILABLE',data:{unit_code:'COMMAND_CREDITS',pool_code:'free',remaining:value},error:null});
const window = (ratio, reset={reset_state:'NOT_PROVIDED',resets_at:null}) => ({metric_id:'go.weekly',scope:'SUBSCRIPTION',kind:'WINDOW',state:'AVAILABLE',data:{window_code:'weekly',remaining_percent:ratio,upstream_limited:false,...reset},error:null});

test('A08: money rounds 28 digits exactly and points preserve all digits',()=>{
 const tiny='0.0000000000000000000000000001';
 const fact=money(tiny);assert.equal(presentAllowanceMetric(fact).value,'USD 0.000');assert.equal(fact.data.remaining,tiny);
 assert.equal(presentAllowanceMetric(point(tiny)).value,tiny);assert.equal(presentAllowanceMetric(point('9007199254740993')).value,'9007199254740993');
 assert.equal(presentAllowanceMetric(money('79228162514264337593543950.3355')).value,'USD 79228162514264337593543950.336');
 assert.equal(presentAllowanceMetric(money('-1.2345000000000000000000000001')).value,'USD -1.235');
 assert.equal(presentAllowanceMetric(money('19.713973328')).value,'USD 19.714');
 assert.equal(presentAllowanceMetric(point('0.084029607700')).value,'0.0840296077');
 for(const zero of ['0','0.000','-0.000'])assert.equal(presentAllowanceMetric(point(zero)).value,'0');
 const split={...money('19.713973328'),data:{currency:'USD',remaining:'19.713973328',categories:[{category_id:'granted',amount:'0'},{category_id:'topped_up',amount:'19.713973328'}]}};
 assert.deepEqual(presentAllowanceMetric(split).categories,[{labelKey:'providerPage.balance.categories.granted',value:'USD 0.000'},{labelKey:'providerPage.balance.categories.topped_up',value:'USD 19.714'}]);
});
test('A07: zero, unavailable, unlimited, no subscription and pools stay distinct',()=>{
 assert.equal(presentAllowanceMetric(money('0')).value,'USD 0.000');
 for(const state of ['UNKNOWN','FAILED','UNLIMITED','NOT_SUBSCRIBED']) {
 const metric={...point('0'),state,data:null};const view=presentAllowanceMetric(metric);assert.equal(view.value,null);assert.ok(view.stateKey.endsWith(state));assert.equal(view.width,null);
 }
 assert.ok(presentAllowanceMetric(point('1')).labelKey.endsWith('.free'));
 assert.ok(presentAllowanceMetric(money('1')).labelKey.endsWith('accountBalance'));
 assert.ok(presentAllowanceMetric({...money('1'),scope:'KEY'}).labelKey.endsWith('keyBudget'));
 assert.ok(allowanceCategoryKey('granted').endsWith('granted'));
});
test('A07/A11: known ratios survive missing/invalid reset; expired snapshots keep old ratio',()=>{
 for(const ratio of ['0','12.345','100']) {
 const none=presentAllowanceMetric(window(ratio));assert.equal(none.value,ratio+'%');assert.equal(none.width,Number(ratio));assert.ok(none.resetKey.endsWith('resetUnknown'));
 const invalid=presentAllowanceMetric(window(ratio,{reset_state:'INVALID',resets_at:null}));assert.equal(invalid.value,ratio+'%');assert.ok(invalid.resetKey.endsWith('resetInvalid'));
 }
 const known=presentAllowanceMetric(window('14.5',{reset_state:'KNOWN',resets_at:1000}),2000);assert.equal(known.expired,true);assert.equal(known.value,'14.5%');assert.equal(known.resetsAt,1000);
 const unknown=presentAllowanceMetric({...window('0'),state:'UNKNOWN',data:null});assert.equal(unknown.width,null);assert.equal(unknown.value,null);
 for(const ratio of ['-1','100.001','NaN','1e2','secret'])assert.equal(presentAllowanceMetric(window(ratio)).width,null);
 for(const reset of [-1,Number.MAX_SAFE_INTEGER,Infinity])assert.ok(presentAllowanceMetric(window('20',{reset_state:'KNOWN',resets_at:reset})).resetKey.endsWith('resetInvalid'));
});
test('A09: malicious error messages and unknown codes never become text or translation keys',async()=>{
 assert.equal(allowanceErrorKey({code:'AUTH_FAILED',message:'<script>fake-secret</script>'}),'providerPage.balance.errors.AUTH_FAILED');
 for(const code of ['<fake-secret>','__proto__','constructor','toString']) assert.equal(allowanceErrorKey({code}),'providerPage.balance.errors.INTERNAL_ERROR');
 assert.equal(allowanceStatusKey('bad'),'providerPage.balance.status.FAILED');
 const en=JSON.parse(await readFile(new URL('../src/i18n/locales/en/messages.json',import.meta.url),'utf8'));
 for(const code of Object.keys(en.providerPage.balance.errors))assert.ok(allowanceErrorKey({code}).endsWith(code));
 const ui=await readFile(new URL('../src/pages/provider/components/ProviderAllowanceMetrics.vue',import.meta.url),'utf8');assert.doesNotMatch(ui,/v-html|\.message|used|usage|spent|consumption/i);assert.match(ui,/view\.width !== null/);
});

test('Ollama Cloud names both money pools even when one balance is unknown', () => {
 const included = { ...money('0'), metric_id: 'ollama_cloud.included.USD' };
 const purchased = { ...money('0'), metric_id: 'ollama_cloud.purchased.USD', state: 'UNKNOWN', data: null };
 const views = [included, purchased].map(metric => presentAllowanceMetric(metric));
 assert.deepEqual(views.map(view => [view.labelKey, view.value, view.namedMoneyPool]), [
  ['providerPage.balance.includedBalance', 'USD 0.000', true],
  ['providerPage.balance.purchasedBalance', null, true],
 ]);
 assert.equal(views[1].stateKey, 'providerPage.balance.states.UNKNOWN');
 assert.equal(presentAllowanceMetric(money('1')).namedMoneyPool, false);
});

test('availability and grouping distinguish no credentials, disabled, unsupported and shared pools',()=>{
 for(const channel_type of ['DEEPSEEK','OPENROUTER','CLINEPASS','NEW_API','OPENCODE_GO','COMMAND_CODE','OLLAMA_CLOUD'])assert.equal(supportsAllowanceQuery({channel_type}),true);
 for(const channel_type of ['OPENAI_COMPATIBLE','RESPONSES_COMPATIBLE','ANTHROPIC_COMPATIBLE','GEMINI_COMPATIBLE','SILICONFLOW','OPENCODE_ZEN','CLIPROXYAPI','XAI','UNKNOWN']){
  for(const is_enabled of [true,false])for(const balance_query_available of [true,false])assert.equal(supportsAllowanceQuery({channel_type,is_enabled,balance_query_available}),false);
 }
 const provider={is_enabled:true,balance_query_available:false,channel_type:'NEW_API'};
 assert.ok(allowanceAvailabilityKey(provider).endsWith('NO_ENABLED_CREDENTIALS'));
 assert.ok(allowanceAvailabilityKey({...provider,is_enabled:false}).endsWith('PROVIDER_DISABLED'));
 assert.ok(allowanceAvailabilityKey({...provider,channel_type:'SILICONFLOW'}).endsWith('unsupported'));
 assert.ok(allowanceAvailabilityKey({...provider,balance_query_available:true}).endsWith('unqueried'));
 for(const key of ['SINGLE','DEDUPLICATED','SUMMED'])assert.ok(allowanceAggregationKey(key).endsWith(key));
 assert.ok(allowanceAggregationKey('constructor').endsWith('unknown'));
});

const sourceKey=id=>({credential_id:id,description:`Key ${id}`,key_mask:`fake***${id}`,metrics:[],error:null});
const detailItem=(keys,groups)=>({keys,groups,error:null});
const detailGroup=(credential_ids,metric)=>({group_id:'internal-group',credential_ids,aggregation:'SINGLE',metric});

test('allowance details preserve account balances, zero budgets and unlimited budgets as distinct facts',()=>{
 const balance=money('19.713973328'),zero={...money('0'),scope:'KEY'},unlimited={...money('0'),scope:'KEY',state:'UNLIMITED',data:null};
 const item=detailItem([sourceKey(1)],[detailGroup([1],balance),detailGroup([1],unlimited),detailGroup([1],zero)]);
 const sections=allowanceDetailSections(item);assert.equal(sections.length,1);assert.deepEqual(sections[0].metrics,[balance,unlimited,zero]);assert.equal(item.groups.length,3);
 const onlyBudget=allowanceDetailSections(detailItem([sourceKey(1)],[detailGroup([1],unlimited)]));assert.deepEqual(onlyBudget[0].metrics,[unlimited]);
});
test('allowance details display proven shared facts once and keep equal unknown-owner facts separate',()=>{
 const keys=[sourceKey(1),sourceKey(2)].map(key=>({...key,metrics:[point('1.2345'),window('75')]})),first=detailGroup([2,1],point('1.2345')),second=detailGroup([1,2],window('75'));
 const shared=allowanceDetailSections(detailItem(keys,[first,second]));assert.equal(shared.length,1);assert.equal(shared[0].metrics.length,2);assert.equal(shared[0].credentials.length,2);assert.deepEqual(first.credential_ids,[2,1]);
 const separate=allowanceDetailSections(detailItem(keys,[detailGroup([1],money('10')),detailGroup([2],money('10'))]));assert.equal(separate.length,2);assert.ok(separate.every(section=>section.metrics[0].data.remaining==='10'));
});
test('allowance details retain all metric states and error context without repeating key-level errors',()=>{
 const invalidReset={...window('75',{reset_state:'INVALID',resets_at:null}),error:{code:'INVALID_RESPONSE',http_status:null,message:'private'}};
 const failed={...window('0'),state:'FAILED',data:null,error:{code:'QUERY_PERMISSION_DENIED',http_status:403,message:'private'}};
 const unknown={...point('0'),state:'UNKNOWN',data:null};
 const section=allowanceDetailSections(detailItem([{...sourceKey(1),error:failed.error}],[point('1.2345'),invalidReset,failed,unknown].map(metric=>detailGroup([1],metric))))[0];
 assert.deepEqual(section.metrics,[point('1.2345'),invalidReset,failed,unknown]);assert.deepEqual(section.errors,[]);
});
test('allowance details preserve failed credentials with no observed groups and do not invent a value',()=>{
 const key={...sourceKey(1),error:{code:'CREDENTIAL_UNAVAILABLE',message:'private',http_status:null}};
 const [section]=allowanceDetailSections(detailItem([key],[]));assert.deepEqual(section.metrics,[]);assert.equal(section.credentials[0].key_mask,'fake***1');assert.deepEqual(section.errors,[key.error]);
});
test('allowance details retain a partial flow failure alongside its already observed balance',()=>{
 const error={code:'TIMEOUT',message:'private',http_status:null},balance=money('10');
 const [section]=allowanceDetailSections(detailItem([{...sourceKey(1),metrics:[balance],error}],[detailGroup([1],balance)]));
 assert.deepEqual(section.metrics,[balance]);assert.deepEqual(section.errors,[error]);
});
test('mixed shared and independent metrics do not produce empty duplicate source sections',()=>{
 const sections=allowanceDetailSections(detailItem([sourceKey(1),sourceKey(2)],[detailGroup([1,2],money('10')),detailGroup([1],point('2')),detailGroup([2],point('3'))]));
 assert.equal(sections.length,3);assert.deepEqual(sections.map(section=>section.metrics.length),[1,1,1]);
});
