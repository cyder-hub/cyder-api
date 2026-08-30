import type { LifecyclePreviewData } from "../services/types/lifecycle";

export function expectedTargetSwitchRevision(
  preview: LifecyclePreviewData,
  logicalModelId: number,
): number {
  const transition = preview.projection.target_transition;
  if (!transition || transition.logical_model_id !== logicalModelId) {
    throw new Error(
      `Target switch preview does not describe Logical Model ${logicalModelId}`,
    );
  }
  return transition.expected_revision;
}
