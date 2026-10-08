export interface ModelCommittedReceipt {
  resource_kind: "model";
  resource_id: number;
  revision: number | null;
}

export function modelCommittedReceipt(error: unknown): ModelCommittedReceipt | null {
  if (typeof error !== "object" || error === null || !("response" in error)) return null;
  const response = (error as { response?: { status?: unknown; data?: {
    code?: unknown; symbol?: unknown; committed?: unknown;
    resource?: { type?: unknown; receipt?: Partial<ModelCommittedReceipt> };
  } } }).response;
  const data = response?.data;
  const receipt = data?.resource?.receipt;
  if (response?.status !== 503 || data?.code !== 1202 || data.symbol !== "RUNTIME_SYNC_FAILED" ||
      data.committed !== true || data.resource?.type !== "MODEL" || !receipt ||
      receipt.resource_kind !== "model" || !Number.isSafeInteger(receipt.resource_id) ||
      (receipt.resource_id ?? 0) <= 0 ||
      (receipt.revision !== null && (!Number.isSafeInteger(receipt.revision) || (receipt.revision ?? -1) < 0))) return null;
  return { resource_kind: "model", resource_id: receipt.resource_id!, revision: receipt.revision! };
}
