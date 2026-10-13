import test from "node:test";
import assert from "node:assert/strict";
import { gzipSync } from "node:zlib";
import { performanceRange,performanceUtcMillis,createPerformanceLogsState,
  validatePerformanceDownload,PERFORMANCE_DOWNLOAD_BYTES } from "../src/services/performanceLogsState.ts";
import { saveBrowserBlob } from "../src/pages/record/payload-analysis/output.ts";

const deferred=()=>{let resolve,reject;const promise=new Promise((yes,no)=>{resolve=yes;reject=no;});return {promise,resolve,reject};};
const now=Date.parse("2026-10-12T12:00:00Z");
const subject=role=>({user_id:1,username:"operator",nickname:"",role,is_enabled:true});
const status={collector:{enabled:true,state:"RUNNING",losses:{queue_full:0,byte_limit:0,invalid_event:0,after_close:0,io_unconfirmed:0,shutdown_unconfirmed:0},tail_loss_unknown:true},files:1,disk_bytes:10,available_file_time_range:{from_ms:1,to_ms:2,basis:"FILE_CREATION_UTC"},export_active:false,max_compressed_bytes:PERFORMANCE_DOWNLOAD_BYTES,max_source_files:256};
const download=range=>{const blob=new Blob([gzipSync('{"kind":"EXPORT_COMPLETE"}\n')]);return {blob,contentType:"application/gzip",contentEncoding:"",contentLength:String(blob.size),disposition:`attachment; filename="cyder-performance-${range.from_ms}-${range.to_ms}.jsonl.gz"`};};
function fixture(overrides={}) {
  let generation=1,actor=subject("admin");const calls={status:[],export:[],save:[]};
  const controller=createPerformanceLogsState({subject:()=>actor,generation:()=>generation,now:()=>now,
    status:async(signal)=>{calls.status.push(signal);return status;},
    download:async(range,signal,progress)=>{calls.export.push({range,signal,progress});return download(range);},
    save:(blob,name)=>calls.save.push({blob,name}),...overrides});
  return {controller,calls,actor(value){actor=value;},switch(){generation++;controller.clear();}};
}
test("fixed export ranges use explicit UTC and reject normalized invalid dates",()=>{
  assert.deepEqual(performanceRange("WEEK",now,"",""),{from_ms:now-7*86400000,to_ms:now});
  assert.equal(performanceUtcMillis("2026-02-30T12:00"),null);
  assert.equal(performanceUtcMillis("2026-10-12T12:00"),now);
  assert.equal(performanceRange("CUSTOM",now,"2026-10-12T12:00","2026-10-12T12:00"),null);
  assert.deepEqual(performanceRange("CUSTOM",now,"2026-10-12T11:00","2026-10-12T12:00"),{from_ms:now-3600000,to_ms:now});
});
test("manager and user issue no status or download requests",async()=>{
  for(const role of ["manager","user"]) {const f=fixture();f.actor(subject(role));await f.controller.load();await f.controller.download();assert.equal(f.calls.status.length,0);assert.equal(f.calls.export.length,0);}
});
test("manual refresh and preparing/download phases prevent reentry with existing data",async()=>{
  const pending=deferred(),load=deferred();let loads=0,sent=0,progress;
  const f=fixture({status:()=>{loads++;return load.promise;},download:(range,signal,onProgress)=>{sent++;progress=onProgress;return pending.promise;}});
  const first=f.controller.load();await f.controller.load();assert.equal(loads,1);load.resolve(status);await first;
  const downloading=f.controller.download();await f.controller.download();assert.equal(sent,1);assert.equal(f.controller.state.phase,"PREPARING");
  progress();assert.equal(f.controller.state.phase,"DOWNLOADING");
  f.controller.setPreset("CUSTOM");assert.equal(f.controller.state.preset,"WEEK","busy range cannot change");
  pending.resolve(download(performanceRange("WEEK",now,"","")));await downloading;
  assert.equal(f.controller.state.phase,"SUCCESS");assert.equal(f.calls.save.length,1);
});
test("identity invalidation cancels old state and downloads before blob save",async()=>{
  const pending=deferred();let signal;
  const f=fixture({download:(range,owned)=>{signal=owned;return pending.promise;}});
  const request=f.controller.download();f.switch();assert.equal(signal.aborted,true);
  pending.resolve(download(performanceRange("WEEK",now,"","")));await request;
  assert.equal(f.calls.save.length,0);assert.equal(f.controller.state.phase,"IDLE");
});
test("disabled collection still exports retained files and failures can be retried",async()=>{
  const disabled={...status,collector:{...status.collector,enabled:false,state:"DISABLED"}};
  const f=fixture({status:async()=>disabled});await f.controller.load();await f.controller.download();
  assert.equal(f.controller.state.status.collector.state,"DISABLED");assert.equal(f.calls.save.length,1);
  for(const [code,expected] of [[413,"TOO_LARGE"],[503,"UNAVAILABLE"],[403,"ACCESS"]]) {
    let failing=true;
    const retry=fixture({download:async(range)=>{if(failing)throw {response:{status:code}};return download(range);}});
    await retry.controller.download();assert.equal(retry.controller.state.error,expected);
    failing=false;await retry.controller.download();assert.equal(retry.controller.state.phase,"SUCCESS");
  }
});
test("error JSON, wrong length, compressed encoding and byte excess never become gzip downloads",async()=>{
  const range=performanceRange("WEEK",now,"","");
  for(const patch of [{contentType:"application/json"},{contentLength:"1"},{contentEncoding:"gzip"},
    {contentLength:String(PERFORMANCE_DOWNLOAD_BYTES+1)},{blob:new Blob(['{"msg":"error"}'])}]) {
    await assert.rejects(validatePerformanceDownload({...download(range),...patch},range));
  }
  const f=fixture({download:async()=>{throw {response:{status:409}};}});await f.controller.download();
  assert.equal(f.controller.state.error,"BUSY");assert.equal(f.calls.save.length,0);
});
test("browser save revokes URLs on success and exceptional click",()=>{
  for(const fail of [false,true]) {const actions=[];
    const deps={createObjectURL:()=>"blob:owned",revokeObjectURL:url=>actions.push(url),
      createAnchor:()=>({href:"",download:"",rel:"",click(){if(fail)throw new Error("click");},remove(){actions.push("remove");}}),appendAnchor(){}};
    const save=()=>saveBrowserBlob({blob:new Blob(["finite"]),filename:"safe.jsonl.gz"},deps);
    if(fail)assert.throws(save);else save();assert.deepEqual(actions,["remove","blob:owned"]);
  }
});
