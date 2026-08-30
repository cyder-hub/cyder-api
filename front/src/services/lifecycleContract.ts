import type { QuickPublishResult } from "./types/lifecycle";

export class LifecycleContractError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "LifecycleContractError";
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function requireLogicalModel(value: unknown): void {
  if (!isRecord(value) || !Number.isSafeInteger(value.id)) {
    throw new LifecycleContractError(
      "Lifecycle response is missing a valid Logical Model resource",
    );
  }
}

function requirePreview(value: unknown): void {
  if (
    !isRecord(value) ||
    !isRecord(value.projection) ||
    typeof value.state_fingerprint !== "string" ||
    !/^[0-9a-f]{64}$/.test(value.state_fingerprint) ||
    typeof value.requires_expanded_confirmation !== "boolean"
  ) {
    throw new LifecycleContractError(
      "Lifecycle response is missing a valid switch preview",
    );
  }
}

export function parseQuickPublishResult(value: unknown): QuickPublishResult {
  if (!isRecord(value) || typeof value.outcome !== "string") {
    throw new LifecycleContractError(
      "Lifecycle response is missing a quick-publish outcome",
    );
  }

  switch (value.outcome) {
    case "CREATED":
    case "UNCHANGED":
      requireLogicalModel(value.logical_model);
      return value as unknown as QuickPublishResult;
    case "SWITCH_REQUIRES_CONFIRMATION":
      requireLogicalModel(value.logical_model);
      requirePreview(value.preview);
      return value as unknown as QuickPublishResult;
    default:
      throw new LifecycleContractError(
        `Unsupported quick-publish outcome: ${value.outcome}`,
      );
  }
}
