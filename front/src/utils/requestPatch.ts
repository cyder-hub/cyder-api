import type {
  JsonValue,
  ApiRequestContractId,
  RequestPatchOperation,
  RequestPatchRule,
  RequestPatchRuleInput,
  RequestPatchVariantInput,
  RequestPatchPlacement,
  ChannelDefinition,
  PatchCapableRequestContract,
} from "@/services/types";
import { PATCH_CAPABLE_REQUEST_CONTRACTS } from "../services/types/requestPatch.ts";

const patchContracts: ReadonlySet<string> = new Set(PATCH_CAPABLE_REQUEST_CONTRACTS);
export function supportedPatchContracts(definition: Pick<ChannelDefinition, "apis"> | undefined): Set<PatchCapableRequestContract> {
  return new Set((definition?.apis ?? []).flatMap(api => patchContracts.has(api.request_contract) ? [api.request_contract as PatchCapableRequestContract] : []));
}

const reservedHeaders = new Set([
  "authorization", "proxy-authorization", "api-key", "x-api-key", "x-goog-api-key",
  "anthropic-version", "cookie", "host", "content-length", "transfer-encoding",
  "accept-encoding", "content-type", "content-encoding", "x-request-id", "x-client-request-id",
  "request-id", "x-amzn-requestid", "x-amz-request-id", "traceparent", "tracestate", "baggage",
]);

export interface RequestPatchRuleEditorState {
  placement: RequestPatchPlacement;
  target: string;
  operation: RequestPatchOperation;
  value_json_text: string;
  description: string;
}

export interface RequestPatchVariantEditorState {
  provider_id: number;
  request_contract: ApiRequestContractId;
  model_id: number | null;
  suffix: string | null;
  enabled: boolean;
  expose_in_models: boolean;
  rules: RequestPatchRuleEditorState[];
}

export function parseRequestPatchValue(
  valueJsonText: string,
  operation: RequestPatchOperation,
): { value_json: JsonValue | null; error: string | null } {
  if (operation === "REMOVE") {
    return { value_json: null, error: null };
  }

  if (!valueJsonText.trim()) {
    return { value_json: null, error: "required" };
  }

  try {
    return { value_json: JSON.parse(valueJsonText) as JsonValue, error: null };
  } catch {
    return { value_json: null, error: "invalid" };
  }
}

export function buildRequestPatchRuleInput(
  form: RequestPatchRuleEditorState,
): { input: RequestPatchRuleInput | null; error: string | null } {
  const target = form.target.trim();
  if (!target) {
    return { input: null, error: "target" };
  }

  if (form.placement === "HEADER" && (reservedHeaders.has(target.toLowerCase()) || target.toLowerCase().endsWith("-request-id"))) {
    return { input: null, error: "reservedHeader" };
  }

  const parsed = parseRequestPatchValue(form.value_json_text, form.operation);
  if (parsed.error) {
    return { input: null, error: parsed.error };
  }

  return {
    input: {
      placement: form.placement,
      target,
      operation: form.operation,
      value_json: parsed.value_json,
      description: form.description.trim() || null,
    },
    error: null,
  };
}

export function buildRequestPatchVariantPayload(
  state: RequestPatchVariantEditorState,
  canInheritRules = false,
): { payload: RequestPatchVariantInput | null; error: string | null } {
  if (state.rules.length === 0) {
    if (state.model_id === null || state.suffix === null) return { payload: null, error: "rulesRequired" };
    if (state.enabled && !canInheritRules) return { payload: null, error: "inheritanceRequired" };
  }
  const rules: RequestPatchRuleInput[] = [];
  for (const rule of state.rules) {
    const result = buildRequestPatchRuleInput(rule);
    if (result.error || !result.input) {
      return { payload: null, error: result.error ?? "invalid" };
    }
    rules.push(result.input);
  }

  return {
    payload: {
      provider_id: state.provider_id,
      request_contract: state.request_contract,
      model_id: state.model_id,
      suffix: state.suffix,
      enabled: state.enabled,
      expose_in_models: state.expose_in_models,
      rules,
    },
    error: null,
  };
}

export function requestPatchRuleToEditorState(
  rule: RequestPatchRule,
): RequestPatchRuleEditorState {
  return {
    placement: rule.placement,
    target: rule.target,
    operation: rule.operation,
    value_json_text: formatRequestPatchValueForEditor(rule.value_json),
    description: rule.description ?? "",
  };
}

export function formatRequestPatchValueForEditor(
  valueJson: string | null,
): string {
  if (valueJson === null) return "";
  try {
    return JSON.stringify(JSON.parse(valueJson), null, 2);
  } catch {
    return valueJson;
  }
}

export function formatRequestPatchValueForDisplay(
  valueJson: string | null,
): string {
  if (valueJson === null) return "—";
  try {
    return JSON.stringify(JSON.parse(valueJson));
  } catch {
    return valueJson;
  }
}

export function variantEditorStateFromAggregate(
  aggregate: {
    variant: {
      provider_id: number;
      request_contract: ApiRequestContractId;
      model_id: number | null;
      current_suffix: string | null;
      is_enabled: boolean;
      expose_in_models: boolean;
    };
    rules: RequestPatchRule[];
  },
): RequestPatchVariantEditorState {
  return {
    provider_id: aggregate.variant.provider_id,
    request_contract: aggregate.variant.request_contract,
    model_id: aggregate.variant.model_id,
    suffix: aggregate.variant.current_suffix,
    enabled: aggregate.variant.is_enabled,
    expose_in_models: aggregate.variant.expose_in_models,
    rules: aggregate.rules.map(requestPatchRuleToEditorState),
  };
}
