import type { AccountSubject } from "./accountScope.ts";
export const PERFORMANCE_DOWNLOAD_BYTES = 128 * 1024 * 1024;
export type PerformancePreset = "DAY" | "WEEK" | "MONTH" | "CUSTOM";
export type PerformanceLogsError = "INVALID_RANGE" | "TOO_LARGE" | "BUSY" | "ACCESS" | "UNAVAILABLE" | "INVALID_FILE";
export class PerformanceLogsFailure extends Error {
  reason:PerformanceLogsError;
  constructor(reason: PerformanceLogsError) { super(reason);this.reason=reason; }
}
export interface PerformanceLogsStatus {
  collector: { enabled:boolean; state:"DISABLED"|"STARTING"|"RUNNING"|"DEGRADED"|"STOPPING"|"STOPPED";
    losses:{queue_full:number;byte_limit:number;invalid_event:number;after_close:number;io_unconfirmed:number;shutdown_unconfirmed:number}; tail_loss_unknown:boolean };
  disk_bytes:number; files:number; available_file_time_range:{from_ms:number|null;to_ms:number|null;basis:string};
  export_active:boolean; max_compressed_bytes:number; max_source_files:number;
}
export interface PerformanceLogsRange { from_ms:number;to_ms:number }
export interface PerformanceDownload { blob:Blob; contentType:string; contentEncoding:string; contentLength:string; disposition:string }
export interface PerformanceLogsDependencies {
  subject():AccountSubject|null; generation():number; now():number;
  status(signal:AbortSignal):Promise<PerformanceLogsStatus>;
  download(range:PerformanceLogsRange,signal:AbortSignal,progress:()=>void):Promise<PerformanceDownload>;
  save(blob:Blob,filename:string):void;
}
export function performanceUtcInput(value:number):string { return new Date(value).toISOString().slice(0,16); }
export function performanceUtcMillis(value:string):number|null {
  if (!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/.test(value)) return null;
  const ms=Date.parse(`${value}:00Z`);
  return Number.isSafeInteger(ms) && ms>=0 && performanceUtcInput(ms)===value ? ms : null;
}
export function performanceRange(preset:PerformancePreset,now:number,from:string,to:string):PerformanceLogsRange|null {
  if (preset!=="CUSTOM") {
    const days=preset==="DAY"?1:preset==="WEEK"?7:30;
    return Number.isSafeInteger(now) && now>0 ? {from_ms:Math.max(0,now-days*86_400_000),to_ms:now}:null;
  }
  const from_ms=performanceUtcMillis(from),to_ms=performanceUtcMillis(to);
  return from_ms!==null && to_ms!==null && to_ms>from_ms ? {from_ms,to_ms}:null;
}
function reason(error:unknown):PerformanceLogsError {
  if (error instanceof PerformanceLogsFailure) return error.reason;
  const status=(error as {response?:{status?:number}})?.response?.status;
  return status===409?"BUSY":status===413?"TOO_LARGE":status===401||status===403?"ACCESS":"UNAVAILABLE";
}
export async function validatePerformanceDownload(value:PerformanceDownload,range:PerformanceLogsRange):Promise<string> {
  const expected=`cyder-performance-${range.from_ms}-${range.to_ms}.jsonl.gz`;
  const disposition=`attachment; filename="${expected}"`;
  const length=Number(value.contentLength);
  if (!Number.isSafeInteger(length) || length<18 || value.blob.size>PERFORMANCE_DOWNLOAD_BYTES || length>PERFORMANCE_DOWNLOAD_BYTES) {
    throw new PerformanceLogsFailure(length>PERFORMANCE_DOWNLOAD_BYTES || value.blob.size>PERFORMANCE_DOWNLOAD_BYTES ? "TOO_LARGE":"INVALID_FILE");
  }
  const magic=new Uint8Array(await value.blob.slice(0,2).arrayBuffer());
  if (value.contentType.split(";",1)[0]?.trim().toLowerCase()!=="application/gzip" || value.contentEncoding ||
    length!==value.blob.size || value.disposition!==disposition || magic[0]!==0x1f || magic[1]!==0x8b) {
    throw new PerformanceLogsFailure("INVALID_FILE");
  }
  return expected;
}
export function createPerformanceLogsState(deps:PerformanceLogsDependencies,changed:()=>void=()=>{}) {
  const state={ status:null as PerformanceLogsStatus|null,loading:false,loadError:null as PerformanceLogsError|null,
    phase:"IDLE" as "IDLE"|"PREPARING"|"DOWNLOADING"|"SUCCESS"|"FAILED",error:null as PerformanceLogsError|null,
    preset:"WEEK" as PerformancePreset,from:performanceUtcInput(deps.now()-7*86_400_000),to:performanceUtcInput(deps.now()) };
  let loadController:AbortController|null=null,downloadController:AbortController|null=null;
  const allowed=()=>deps.subject()?.role==="admin" && deps.subject()?.is_enabled===true;
  const busy=()=>state.phase==="PREPARING"||state.phase==="DOWNLOADING";
  const current=(generation:number,controller:AbortController)=>generation===deps.generation() && !controller.signal.aborted && allowed();
  async function load() {
    if (!allowed() || state.loading) return;
    const controller=new AbortController();loadController=controller;const generation=deps.generation();
    state.loading=true;state.loadError=null;changed();
    try { const status=await deps.status(controller.signal);if(current(generation,controller))state.status=status; }
    catch(error) { if(current(generation,controller))state.loadError=reason(error); }
    finally { if(loadController===controller) {loadController=null;state.loading=false;changed();} }
  }
  async function download() {
    if (!allowed() || busy()) return;
    const range=performanceRange(state.preset,deps.now(),state.from,state.to);
    if(!range) {state.phase="FAILED";state.error="INVALID_RANGE";changed();return;}
    const controller=new AbortController();downloadController=controller;const generation=deps.generation();
    state.phase="PREPARING";state.error=null;changed();
    try {
      const file=await deps.download(range,controller.signal,()=>{
        if(current(generation,controller)) {state.phase="DOWNLOADING";changed();}
      });
      if(!current(generation,controller))return;
      const filename=await validatePerformanceDownload(file,range);
      if(!current(generation,controller))return;
      deps.save(file.blob,filename);state.phase="SUCCESS";
    } catch(error) { if(current(generation,controller)) {state.phase="FAILED";state.error=reason(error);} }
    finally { if(downloadController===controller) {downloadController=null;changed();} }
  }
  function clear() {
    loadController?.abort();downloadController?.abort();loadController=null;downloadController=null;
    state.status=null;state.loading=false;state.loadError=null;state.phase="IDLE";state.error=null;changed();
  }
  function selectionChanged() {state.phase="IDLE";state.error=null;changed();}
  function setPreset(value:PerformancePreset) { if(!busy()) {state.preset=value;selectionChanged();} }
  function setFrom(value:string) { if(!busy()) {state.from=value;selectionChanged();} }
  function setTo(value:string) { if(!busy()) {state.to=value;selectionChanged();} }
  return {state,load,download,clear,busy,allowed,setPreset,setFrom,setTo};
}
