import type { ChannelType, ModelCapability, ProviderCredentialSummary } from "../../../services/types";

/** Saved target facts shared by viewing and editing. No CRUD state or Secret values. */
export interface ProviderDiagnosticModel {
  readonly id: number | null;
  readonly public_name: string;
  readonly is_enabled: boolean;
  readonly capabilities: readonly ModelCapability[];
}
export type ProviderDiagnosticCredential = Readonly<Pick<ProviderCredentialSummary, "id" | "credential_form" | "description" | "key_mask" | "is_enabled">>;
export interface ProviderDiagnosticTargets {
  readonly id: number | null;
  readonly channel_type: ChannelType;
  readonly models: readonly ProviderDiagnosticModel[];
  readonly provider_credentials: readonly ProviderDiagnosticCredential[];
}
