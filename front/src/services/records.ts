import { getRawManagerResponse, request } from "./http";
import { buildRecordListQuery } from "./query";
import type {
  RequestDiagnosticTimeline,
  RequestArtifactContentResponse,
  RequestArtifactList,
  RequestArtifactPathKind,
  RequestEvidenceRuntime,
  RequestRecordDetail,
  RequestRecordListPage,
  RequestRecordListParams,
} from "./types";

export {
  downloadManagerArtifact,
  readManagerArtifact,
} from "./managerArtifactRuntime";

export function getRequestRecordList(
  params: RequestRecordListParams,
  parent?:string,
): Promise<RequestRecordListPage> {
  const query = buildRecordListQuery(params);
  return request.get(
    `/api/admin/request-records${query ? `?${query}` : ""}`,
    { _cyderPerformanceParent:parent },
  );
}

export function getRequestRecordDetail(
  requestId: string,
): Promise<RequestRecordDetail> {
  return request.get(
    `/api/admin/request-records/${encodeURIComponent(requestId)}`,
  );
}

export function getRequestEvidenceRuntime(
  signal?: AbortSignal,
): Promise<RequestEvidenceRuntime> {
  return request.get("/api/admin/request-evidence/runtime", { signal });
}

export function getRequestRecordDiagnostics(
  requestId: string,
): Promise<RequestDiagnosticTimeline> {
  return request.get(
    `/api/admin/request-records/${encodeURIComponent(requestId)}/diagnostics`,
  );
}

export function getRequestRecordArtifacts(
  requestId: string,
  signal?: AbortSignal,
): Promise<RequestArtifactList> {
  return request.get(
    `/api/admin/request-records/${encodeURIComponent(requestId)}/artifacts`,
    { signal },
  );
}

function responseHeader(
  headers: Awaited<ReturnType<typeof getRawManagerResponse>>["headers"],
  name: string,
): string {
  const get = (headers as { get?: (headerName: string) => unknown }).get;
  if (typeof get === "function") {
    const value = get.call(headers, name);
    return typeof value === "string" ? value : "";
  }
  const values = headers as Record<string, unknown>;
  const value = values[name] ?? values[name.toLowerCase()];
  return typeof value === "string" ? value : "";
}

export async function getRequestRecordArtifactContent(
  requestId: string,
  artifactKind: RequestArtifactPathKind,
  signal?: AbortSignal,
): Promise<RequestArtifactContentResponse> {
  const response = await getRawManagerResponse<ArrayBuffer>(
    `/api/admin/request-records/${encodeURIComponent(requestId)}/artifacts/${artifactKind}/content`,
    { responseType: "arraybuffer", signal },
  );
  const contentLength = Number(responseHeader(response.headers, "content-length"));
  return {
    body: response.data,
    status: response.status,
    headers: {
      content_type: responseHeader(response.headers, "content-type"),
      content_encoding:
        responseHeader(response.headers, "content-encoding") || null,
      content_length:
        Number.isSafeInteger(contentLength) && contentLength >= 0
          ? contentLength
          : null,
      content_disposition: responseHeader(
        response.headers,
        "content-disposition",
      ),
    },
  };
}
