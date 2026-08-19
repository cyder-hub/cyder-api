import { request } from "./http";
import { buildRecordListQuery } from "./query";
import type {
  RequestRecordDetail,
  RequestRecordListPage,
  RequestRecordListParams,
} from "./types";

export function getRequestRecordList(
  params: RequestRecordListParams,
): Promise<RequestRecordListPage> {
  const query = buildRecordListQuery(params);
  return request.get(
    `/ai/manager/api/request-records${query ? `?${query}` : ""}`,
  );
}

export function getRequestRecordDetail(
  requestId: string,
): Promise<RequestRecordDetail> {
  return request.get(
    `/ai/manager/api/request-records/${encodeURIComponent(requestId)}`,
  );
}
