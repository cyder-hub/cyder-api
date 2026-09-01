import type {
  RequestLogicalModelSnapshot,
  RequestedModelIdentity,
} from "@/services/types";

export type RequestIdentityState =
  | "LOGICAL_CURRENT"
  | "LOGICAL_DELETED"
  | "LOGICAL_UNRESOLVED"
  | "DIRECT"
  | "UNKNOWN";

export interface RequestIdentityPresentation {
  state: RequestIdentityState;
  fullName: string | null;
  baseName: string | null;
  suffix: string | null;
  variant: RequestedModelIdentity["variant"];
  logicalModel: RequestLogicalModelSnapshot | null;
}

export function presentRequestIdentity(
  requestedModel: RequestedModelIdentity,
  logicalModel: RequestLogicalModelSnapshot | null,
): RequestIdentityPresentation {
  let state: RequestIdentityState;
  if (requestedModel.namespace === "LOGICAL") {
    state = logicalModel
      ? logicalModel.exists
        ? "LOGICAL_CURRENT"
        : "LOGICAL_DELETED"
      : "LOGICAL_UNRESOLVED";
  } else if (requestedModel.namespace === "DIRECT") {
    state = "DIRECT";
  } else {
    state = "UNKNOWN";
  }

  return {
    state,
    fullName: requestedModel.full_name,
    baseName: requestedModel.base_name,
    suffix: requestedModel.suffix,
    variant: requestedModel.variant,
    logicalModel,
  };
}
