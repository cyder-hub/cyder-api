/** Current session/group and immutable Catalog projection. It does not prove
 * API Key validity, current balance/admission, body legality, or reachability. */
export type SelfConnectionProtocol = "OPENAI" | "RESPONSES" | "ANTHROPIC" | "GEMINI";
export type SelfConnectionOperation = "CONVERSATION" | "EMBEDDING" | "RERANK" | "IMAGE_GENERATION" | "IMAGE_EDIT" | "COUNT_TOKENS";
export type SelfConnectionShapeKind = "TEXT" | "TEXT_DOCUMENTS" | "IMAGE_PROMPT" | "LOCAL_IMAGE" | "GEMINI_IMAGE";
export interface SelfConnectionShape {
  kind: SelfConnectionShapeKind;
  non_stream: boolean;
  stream: boolean;
}
export interface SelfConnectionCell {
  protocol: SelfConnectionProtocol;
  operation: SelfConnectionOperation;
  root_path: "/ai/openai" | "/ai/anthropic" | "/ai/gemini";
  /** Gemini {model} is replaced with the separately URL-encoded complete name. */
  path: string;
  stream_path: string | null;
  sdk_api_version: "v1" | "v1beta";
  non_stream: boolean;
  stream: boolean;
  shapes: SelfConnectionShape[];
  body_planning_required: true;
  image_resource_limits: boolean;
}
export interface SelfModelConnection {
  format_version: 1;
  route_contract_version: 1;
  name: string;
  base_name: string;
  suffix: string | null;
  identity: "PHYSICAL" | "LOGICAL";
  versions: {
    provider: string;
    physical_model: string;
    logical_model: string | null;
    group_access: string;
  };
  as_of_ms: number;
  cells: SelfConnectionCell[];
}
