import type {
  CostAnalysisLogicalBucket,
  CostAnalysisTopRow,
} from "@/services/types";

export function costLogicalBucketKey(bucket: CostAnalysisLogicalBucket): string {
  return bucket.kind === "LOGICAL_MODEL"
    ? `LOGICAL_MODEL:${bucket.logical_model_id}`
    : bucket.kind;
}

export function costTopRowKey(row: CostAnalysisTopRow): string {
  if (row.dimension === "LOGICAL_MODEL") {
    return `LOGICAL_MODEL:${costLogicalBucketKey(row.bucket)}`;
  }
  if (row.dimension === "CHANNEL_API") {
    return `CHANNEL_API:${row.provider_id}:${row.channel_type}:${row.api_id}`;
  }
  return `${row.dimension}:${row.id}`;
}
