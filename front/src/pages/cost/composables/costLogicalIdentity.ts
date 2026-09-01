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
  return row.dimension === "LOGICAL_MODEL"
    ? `LOGICAL_MODEL:${costLogicalBucketKey(row.bucket)}`
    : `${row.dimension}:${row.id}`;
}
