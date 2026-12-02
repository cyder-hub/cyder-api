import type { RequestRecordListItem } from "@/services/types";

export interface RecordModelIdentity {
  /** Logical Model public name, present only for Logical requests. */
  logicalModelName: string | null;
  /** Physical model public name that served the request. */
  physicalModelName: string | null;
  /** Upstream model name, present only when it differs from the physical model. */
  upstreamModelName: string | null;
  /** Whether any identity fact goes beyond the requested model name. */
  hasDetails: boolean;
}

type ModelIdentityRecord = Pick<
  RequestRecordListItem,
  "logical_model_name" | "physical_model_name" | "upstream_model_name"
>;

function normalized(value: string | null | undefined): string | null {
  const trimmed = value?.trim();
  return trimmed ? trimmed : null;
}

export function buildRecordModelIdentity(
  record: ModelIdentityRecord,
): RecordModelIdentity {
  const logicalModelName = normalized(record.logical_model_name);
  const physicalModelName = normalized(record.physical_model_name);
  const upstream = normalized(record.upstream_model_name);
  const upstreamModelName =
    upstream && upstream !== physicalModelName ? upstream : null;
  return {
    logicalModelName,
    physicalModelName,
    upstreamModelName,
    hasDetails: logicalModelName !== null || upstreamModelName !== null,
  };
}
