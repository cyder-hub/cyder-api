import type {
  ModelBillingProfile,
  ModelCapability,
  ModelChannelOperation,
} from "@/services/types";
import type { ModelNameState } from "./composables/modelNameState";

export interface EditingModelData extends ModelNameState {
  id: number;
  revision: number;
  provider_id: number;
  capabilities: ModelCapability[];
  default_image_tool_model_id: number | null;
  billing_profiles: ModelBillingProfile[];
  is_enabled: boolean;
  direct_access_enabled: boolean;
  channel_operations: ModelChannelOperation[];
}
