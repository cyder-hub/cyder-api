import type {
  ModelBillingProfile,
  ModelCapability,
  ModelChannelOperation,
} from "@/services/types";

export interface EditingModelData {
  id: number;
  revision: number;
  provider_id: number;
  public_name: string;
  upstream_model_name: string;
  capabilities: ModelCapability[];
  default_image_tool_model_id: number | null;
  billing_profiles: ModelBillingProfile[];
  is_enabled: boolean;
  direct_access_enabled: boolean;
  channel_operations: ModelChannelOperation[];
}
