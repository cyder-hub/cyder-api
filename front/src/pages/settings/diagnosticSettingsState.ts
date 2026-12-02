import { computed, ref } from "vue";
import { currentAccountGeneration, onAccountScopeChange, type AccountSubject } from "../../services/accountScope.ts";
import { mayPerformUserOperation } from "../../router/management-permissions.ts";
import type { ModelDiagnosticSettings, UpdateModelDiagnosticSettingsPayload } from "../../services/types/modelDiagnostics.ts";
import type { UserKeyOption } from "../../services/types/users.ts";

export const NO_DIAGNOSTIC_KEY = "NONE";
export function committedDiagnosticSettingsRevision(cause: unknown): number | null {
  if (typeof cause !== "object" || cause === null || !("response" in cause)) return null;
  const response = (cause as { response?: { status?: unknown; data?: {
    code?: unknown; symbol?: unknown; committed?: unknown;
    resource?: { type?: unknown; revision?: unknown };
  } } }).response;
  const data = response?.data;
  const revision = data?.resource?.revision;
  return response?.status === 503 && data?.code === 1236 &&
    data.symbol === "MODEL_DIAGNOSTIC_SETTINGS_COMMITTED_RESULT_UNAVAILABLE" &&
    data.committed === true && data.resource?.type === "DIAGNOSTIC_SETTINGS" &&
    typeof revision === "number" && Number.isSafeInteger(revision) && revision >= 0 ? revision : null;
}
interface Dependencies {
  subject: () => AccountSubject | null;
  get: (signal: AbortSignal) => Promise<ModelDiagnosticSettings>;
  keys: (signal: AbortSignal) => Promise<UserKeyOption[]>;
  update: (payload: UpdateModelDiagnosticSettingsPayload, signal: AbortSignal) => Promise<ModelDiagnosticSettings>;
  saved: () => void;
}

export function createDiagnosticSettingsState(deps: Dependencies) {
  const settings = ref<ModelDiagnosticSettings | null>(null);
  const apiKeys = ref<UserKeyOption[]>([]);
  const selected = ref(NO_DIAGNOSTIC_KEY);
  const loading = ref(true);
  const saving = ref(false);
  const error = ref<"loadFailed" | "saveFailed" | "conflict" | "savedReadbackFailed" | null>(null);
  const conflict = ref(false);
  const canWrite = computed(() => mayPerformUserOperation(deps.subject(), "DIAGNOSTICS_SETTINGS_WRITE"));
  const dirty = computed(() => settings.value !== null && selected.value !== String(settings.value.default_api_key_id ?? NO_DIAGNOSTIC_KEY));
  const generation = currentAccountGeneration();
  let controller: AbortController | null = null;
  let disposed = false;
  const current = (request: AbortController) => !disposed && !request.signal.aborted
    && generation === currentAccountGeneration() && mayPerformUserOperation(deps.subject(), "DIAGNOSTICS_SETTINGS_READ");

  async function load(preserveSelection?: string): Promise<void> {
    if (disposed || !mayPerformUserOperation(deps.subject(), "DIAGNOSTICS_SETTINGS_READ")) return;
    controller?.abort();
    const request = new AbortController();
    controller = request;
    loading.value = true;
    error.value = null;
    try {
      const [next, keys] = await Promise.all([deps.get(request.signal), canWrite.value ? deps.keys(request.signal) : Promise.resolve([])]);
      if (!current(request)) return;
      settings.value = next;
      apiKeys.value = keys;
      selected.value = preserveSelection ?? String(next.default_api_key_id ?? NO_DIAGNOSTIC_KEY);
    } catch {
      if (current(request)) error.value = "loadFailed";
    } finally {
      if (current(request)) loading.value = false;
    }
  }

  async function save(): Promise<void> {
    if (disposed || !canWrite.value || !settings.value || !dirty.value || saving.value || loading.value) return;
    const intended = selected.value;
    const payload = { expected_revision: settings.value.revision, default_api_key_id: intended === NO_DIAGNOSTIC_KEY ? null : Number(intended) };
    controller?.abort();
    const request = new AbortController();
    controller = request;
    saving.value = true;
    error.value = null;
    conflict.value = false;
    try {
      const result = await deps.update(payload, request.signal);
      if (!current(request) || !canWrite.value) return;
      settings.value = result;
      selected.value = String(result.default_api_key_id ?? NO_DIAGNOSTIC_KEY);
      deps.saved();
    } catch (cause) {
      if (!current(request)) return;
      if (committedDiagnosticSettingsRevision(cause) !== null) {
        settings.value = null;
        apiKeys.value = [];
        selected.value = NO_DIAGNOSTIC_KEY;
        await load();
        if (!disposed && generation === currentAccountGeneration() && canWrite.value) {
          if (settings.value) deps.saved();
          else error.value = "savedReadbackFailed";
        }
        return;
      }
      const response = (cause as { response?: { status?: number; data?: { code?: number; symbol?: string } } } | null)?.response;
      if (response?.status === 409 && response.data?.code === 1223 && response.data.symbol === "MODEL_DIAGNOSTIC_SETTINGS_REVISION_CONFLICT") {
        await load(intended);
        if (!disposed && generation === currentAccountGeneration()) {
          conflict.value = true;
          if (!error.value) error.value = "conflict";
        }
      } else error.value = "saveFailed";
    } finally {
      if (!disposed && generation === currentAccountGeneration()) saving.value = false;
    }
  }

  function dispose(): void {
    disposed = true;
    controller?.abort();
    settings.value = null;
    apiKeys.value = [];
    selected.value = NO_DIAGNOSTIC_KEY;
    error.value = null;
    conflict.value = false;
    loading.value = false;
    saving.value = false;
    stopScope();
  }
  const stopScope = onAccountScopeChange(dispose);
  return { settings, apiKeys, selected, loading, saving, error, conflict, canWrite, dirty, load, save, dispose };
}
