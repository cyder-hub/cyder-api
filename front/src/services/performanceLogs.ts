import { request,postRawManagerResponse } from "./http";
import { PERFORMANCE_DOWNLOAD_BYTES,PerformanceLogsFailure,
  type PerformanceLogsStatus,type PerformanceLogsRange,type PerformanceDownload } from "./performanceLogsState.ts";

export function getPerformanceLogsStatus(signal:AbortSignal):Promise<PerformanceLogsStatus> {
  return request.get("/api/admin/performance-logs/status",{signal});
}
export async function downloadPerformanceLogs(range:PerformanceLogsRange,signal:AbortSignal,progress:()=>void):Promise<PerformanceDownload> {
  const controller=new AbortController();let oversized=false;
  const abort=()=>controller.abort();
  if(signal.aborted)controller.abort();else signal.addEventListener("abort",abort,{once:true});
  try {
    const response=await postRawManagerResponse<Blob>("/api/admin/performance-logs/export",range,{
      signal:controller.signal,responseType:"blob",
      onDownloadProgress:event=> {
        if(event.loaded>PERFORMANCE_DOWNLOAD_BYTES || (event.total??0)>PERFORMANCE_DOWNLOAD_BYTES) {
          oversized=true;controller.abort();return;
        }
        progress();
      },
    });
    return {blob:response.data,contentType:String(response.headers["content-type"]??""),
      contentEncoding:String(response.headers["content-encoding"]??""),contentLength:String(response.headers["content-length"]??""),
      disposition:String(response.headers["content-disposition"]??"")};
  } catch(error) { if(oversized)throw new PerformanceLogsFailure("TOO_LARGE");throw error; }
  finally {signal.removeEventListener("abort",abort);}
}
