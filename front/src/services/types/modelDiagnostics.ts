import type { ChannelApiId, ChannelType } from "./providers";
import type { RequestRecordStatus } from "./records";

export type DiagnosticApiKeyAvailability =
  | "UNCONFIGURED"
  | "AVAILABLE"
  | "DISABLED"
  | "EXPIRED"
  | "MISSING";

export interface DiagnosticApiKeyReference {
  id: number;
  current_version_id: number;
  name: string;
  key_prefix: string;
  key_last4: string;
}

export interface ModelDiagnosticSettings {
  default_api_key_id: number | null;
  default_api_key: DiagnosticApiKeyReference | null;
  availability: DiagnosticApiKeyAvailability;
  revision: number;
  updated_at: number;
}

export interface UpdateModelDiagnosticSettingsPayload {
  expected_revision: number;
  default_api_key_id: number | null;
}

export type DiagnosticEntryKind =
  | "MODEL_QUICK"
  | "ALL_MODELS"
  | "CREDENTIAL_QUICK"
  | "ALL_CREDENTIALS"
  | "MODEL_ADVANCED";
export type DiagnosticIntent = "PREVIEW" | "PREPARE";
export type DiagnosticExecutionStatus =
  | "PENDING" | "RUNNING" | "SUCCEEDED" | "FAILED"
  | "INTERRUPTED" | "NOT_EXECUTED" | "NOT_APPLICABLE";

export interface ModelDiagnosticPlanRequest {
  intent: DiagnosticIntent;
  entry_kind: DiagnosticEntryKind;
  model_id?: number;
  provider_credential_id?: number;
  reference_model_id?: number;
  host_model_id?: number;
  api_ids?: ChannelApiId[];
  case_ids?: string[];
  api_case_selections?: Array<{ api_id: ChannelApiId; case_ids: string[] }>;
  preview_fingerprint?: string;
}

export interface ModelDiagnosticPlanItem {
  case_id: string;
  model_id: number;
  model_version_id: number;
  model_name: string;
  hosted_tool_model_id?: number;
  hosted_tool_model_version_id?: number;
  provider_credential_id: number | null;
  api: { channel_type: ChannelType; api_id: ChannelApiId };
  executable: boolean;
  exclusion_reason?: string;
  max_requests: number;
  involved_images: number;
  execution_credential?: string;
}

export interface ModelDiagnosticPlan {
  intent: DiagnosticIntent;
  entry_kind: DiagnosticEntryKind;
  provider_id: number;
  provider_version_id: number;
  fingerprint: string;
  max_requests: number;
  involved_images: number;
  consumer: {
    api_key_id: number;
    name: string;
    key_prefix: string;
    key_last4: string;
  };
  items: ModelDiagnosticPlanItem[];
}

export interface ModelDiagnosticKnownCost {
  currency: string;
  amount_picos: string;
}

export interface ModelDiagnosticCaseResult {
  status: DiagnosticExecutionStatus;
  assertion_status: "NOT_EVALUATED" | "PASSED" | "FAILED";
  request_ids: string[];
  request_statuses: RequestRecordStatus[];
  persistence_statuses: Array<"INSERTED" | "ALREADY_PERSISTED" | "FAILED" | "UNAVAILABLE">;
  billing_confirmed: boolean;
  known_costs: ModelDiagnosticKnownCost[];
  unknown_cost_request_count: number;
  component_count: number;
  input_tokens: number | null;
  output_tokens: number | null;
  elapsed_ms: number;
  error?: string;
  failure_code?: string;
}

export interface ExecuteModelDiagnosticResponse {
  case_id: string;
  result: ModelDiagnosticCaseResult;
}
