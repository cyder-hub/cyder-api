import { createPersonalReadQueue } from "../../personalRead.ts";
import type { PersonalReadScope } from "../../personalRead.ts";
import { assertAdminDefinition, createAdminReadBlock } from "../../../composables/adminStatisticsRead.ts";
import type { AdminOptionPage } from "../../../composables/adminStatisticsBlocks.ts";
import type { AdminContext, AdminOptions, AdminOptionsInput } from "../../../services/types/adminStatistics.ts";
import { buildOperationsHistoryScope } from "./useRecordQuery.ts";
import type { RecordFilters } from "../types";
type Kind="USER"|"KEY";
interface Dependencies extends PersonalReadScope {
  context(signal:AbortSignal):Promise<AdminContext>;
  options(input:AdminOptionsInput,signal:AbortSignal):Promise<AdminOptions>;
}
export function createRecordHistoryOptions(deps:Dependencies,notify:()=>void=()=>{}) {
  const queue=createPersonalReadQueue(),context=createAdminReadBlock<AdminContext>(deps,notify,queue);
  const blocks={USER:createAdminReadBlock<AdminOptionPage>(deps,notify,queue),KEY:createAdminReadBlock<AdminOptionPage>(deps,notify,queue)};
  let filters:RecordFilters|null=null,round=0,contextTask:Promise<void>|null=null;
  const tasks=new Map<Kind,{search:string;offset:number;retained:AdminOptionPage["items"]}>();
  function readyContext(){
    if(context.state.status==="success")return Promise.resolve();
    if(!contextTask){
      const work=context.read(async signal=>{const value=await deps.context(signal);assertAdminDefinition(value.definition);return value;});
      contextTask=work;void work.finally(()=>{if(contextTask===work)contextTask=null;});
    }
    return contextTask;
  }
  async function read(kind:Kind) {
    const version=round,generation=deps.generation();await readyContext();
    if(version!==round||generation!==deps.generation()||deps.blocked())return;
    const task=tasks.get(kind),block=blocks[kind];if(!task||!filters)return;
    if(context.state.status!=="success") {block.reset("failure");block.state.issue=context.state.issue;notify();return;}
    const input:AdminOptionsInput={...buildOperationsHistoryScope(filters,context.state.data!),kind,search:task.search,page:{limit:20,offset:task.offset}};
    await block.read(async signal=>{const page=await deps.options(input,signal);return {items:[...new Map([...task.retained,...page.items].map(item=>[item.id,item])).values()],total:page.total,nextOffset:task.offset+page.items.length,search:task.search};});
  }
  function open(kind:Kind,search="",more=false) {
    const block=blocks[kind],data=block.state.data;
    if(more&&(!data||block.state.status!=="success"||BigInt(data.nextOffset)>=BigInt(data.total)))return;
    tasks.set(kind,{search:more?data!.search:search.trim().slice(0,128),offset:more?data!.nextOffset:0,retained:more?data!.items:[]});
    block.reset("idle",more);void read(kind);
  }
  function close(kind:Kind){tasks.delete(kind);blocks[kind].interrupt();notify();}
  function scope(next:RecordFilters){if(JSON.stringify(next)===JSON.stringify(filters))return;round++;filters={...next};tasks.clear();Object.values(blocks).forEach(block=>block.reset());notify();}
  function retry(kind:Kind){if(blocks[kind].state.status!=="failure"||blocks[kind].state.issue?.reason==="DEFINITION_CONFLICT")return;if(context.state.status==="failure")context.reset();blocks[kind].reset();void read(kind);}
  function pause(){context.interrupt();contextTask=null;Object.values(blocks).forEach(block=>block.interrupt());queue.pause();}
  function resume(){if(deps.blocked())return;queue.resume();for(const kind of tasks.keys())void read(kind);}
  function clear(){round++;pause();filters=null;tasks.clear();context.reset();Object.values(blocks).forEach(block=>block.reset());notify();}
  return {state:{USER:blocks.USER.state,KEY:blocks.KEY.state},scope,open,close,retry,pause,resume,clear,queue};
}
