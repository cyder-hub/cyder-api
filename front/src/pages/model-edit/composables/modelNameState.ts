/** UI-only naming mode. The API always receives two explicit names. */
export interface ModelNames {
  public_name: string;
  upstream_model_name: string;
}
export interface ModelNameState extends ModelNames {
  custom_call_name: boolean;
}
export type ModelNameError = "required" | "publicTooLong" | "upstreamTooLong" | "invalidCharacters" | "customNameMustDiffer";

export function hydrateModelNames(names: ModelNames): ModelNameState {
  return { public_name: names.public_name, upstream_model_name: names.upstream_model_name, custom_call_name: names.public_name.trim() !== names.upstream_model_name.trim() };
}

export function setMainModelName(state: ModelNameState, value: string): ModelNameState {
  return { ...state, upstream_model_name: value, public_name: state.custom_call_name ? state.public_name : value };
}

export function setCustomCallName(state: ModelNameState, enabled: boolean): ModelNameState {
  return { ...state, custom_call_name: enabled, public_name: enabled ? state.public_name : state.upstream_model_name };
}

export function normalizedModelNames(state: ModelNameState): ModelNames {
  const upstream_model_name = state.upstream_model_name.trim();
  return { upstream_model_name, public_name: state.custom_call_name ? state.public_name.trim() : upstream_model_name };
}

export function modelNameError(state: ModelNameState): ModelNameError | null {
  const names = normalizedModelNames(state);
  if (!names.upstream_model_name || !names.public_name) return "required";
  if ([...names.public_name].length > 255) return "publicTooLong";
  if ([...names.upstream_model_name].length > 1024) return "upstreamTooLong";
  if (/[\u0000-\u001f\u007f-\u009f]/u.test(names.public_name + names.upstream_model_name)) return "invalidCharacters";
  if (state.custom_call_name && names.public_name === names.upstream_model_name) return "customNameMustDiffer";
  return null;
}

export function modelCallingName(providerKey: string, state: ModelNameState): string {
  return `${providerKey}/${normalizedModelNames(state).public_name}`;
}
