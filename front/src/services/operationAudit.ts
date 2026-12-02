import { request } from "./http";
import type { OperationAuditDetail, OperationAuditFilters, OperationAuditOptions, OperationAuditPage, OperationAuditQuery } from "./types/operationAudit";

const root = "/api/admin/operation-records";
export const listOperationAudit = (params: OperationAuditQuery, signal?: AbortSignal): Promise<OperationAuditPage> =>
  request.get(root, { params, signal });
export const getOperationAuditOptions = (params: OperationAuditFilters, signal?: AbortSignal): Promise<OperationAuditOptions> =>
  request.get(`${root}/options`, { params, signal });
export const getOperationAudit = (id: string, signal?: AbortSignal): Promise<OperationAuditDetail> =>
  request.get(`${root}/${id}`, { signal });
