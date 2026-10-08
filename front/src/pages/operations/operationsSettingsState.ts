import { computed, ref } from "vue";
import { currentAccountGeneration, onAccountScopeChange, type AccountSubject } from "../../services/accountScope.ts";
import { mayPerformUserOperation } from "../../router/management-permissions.ts";
import { validOperationsRules } from "./operationsRules.ts";
import {
  OPERATIONS_SECRET_FIELDS, type OperationsSecretField, type OperationsSecretUpdate,
  type OperationsSettings, type OperationsSettingsUpdate, type OperationsTestInput,
  type OperationsTestReceipt, type OperationsRule, type OperationsSmtpSecurity,
} from "../../services/types/operations.ts";

export interface OperationsSecretDraft { action: "KEEP" | "CLEAR" | "REPLACE"; value: string }
export interface OperationsSettingsDraft {
  webhook_enabled: boolean;
  smtp_present: boolean;
  smtp: { enabled: boolean; host: string; port: number; security: OperationsSmtpSecurity; sender: string; recipients: string };
  rules: OperationsRule[];
  secrets: Record<OperationsSecretField, OperationsSecretDraft>;
}
export type OperationsSettingsError = "loadFailed" | "invalidInput" | "conflict" | "unavailable" | "writeUnknown" | "saveFailed" | "testUnknown" | "testFailed" | "notAdmitted";
const emptySecrets = (): OperationsSettingsDraft["secrets"] => ({ webhook_url: { action: "KEEP", value: "" }, webhook_signing_key: { action: "KEEP", value: "" }, smtp_username: { action: "KEEP", value: "" }, smtp_password: { action: "KEEP", value: "" } });
const copyRules = (rules: OperationsRule[]) => JSON.parse(JSON.stringify(rules)) as OperationsRule[];
export function operationsSettingsDraft(settings: OperationsSettings): OperationsSettingsDraft {
  return {
    webhook_enabled: settings.webhook.enabled, smtp_present: settings.smtp !== null,
    smtp: settings.smtp ? { enabled: settings.smtp.enabled, host: settings.smtp.host, port: settings.smtp.port, security: settings.smtp.security, sender: settings.smtp.sender, recipients: settings.smtp.recipients.join("\n") }
      : { enabled: false, host: "", port: 465, security: "SMTPS", sender: "", recipients: "" },
    rules: copyRules(settings.rules), secrets: emptySecrets(),
  };
}
function mailbox(value: string): string | null {
  const parts = value.split("@"); if (parts.length !== 2 || value.length > 254) return null;
  const [local, domain] = parts;
  if (!local || local.length > 64 || local.startsWith(".") || local.endsWith(".") || local.includes("..") || !/^[A-Za-z0-9.!#$%&'*+\-/=?^_`{|}~]+$/.test(local)) return null;
  if (!domain || domain.length > 253 || domain.split(".").some(label => !/^[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?$/.test(label))) return null;
  return `${local}@${domain.toLowerCase()}`;
}
function secret(draft: OperationsSettingsDraft, field: OperationsSecretField): OperationsSecretUpdate | null {
  const value = draft.secrets[field];
  if (value.action === "KEEP" || value.action === "CLEAR") return { action: value.action };
  if (value.action !== "REPLACE" || !value.value || /[\u0000-\u001f\u007f]/.test(value.value)) return null;
  const bytes = new TextEncoder().encode(value.value).length;
  if (field === "webhook_url") {
    try { const url = new URL(value.value); if (url.protocol !== "https:" || !url.hostname || url.username || url.password || url.hash || /\s/.test(value.value) || bytes > 4096) return null; } catch { return null; }
  } else if (field === "webhook_signing_key" ? bytes < 32 || bytes > 256 : bytes > (field === "smtp_username" ? 256 : 2048)) return null;
  return { action: "REPLACE", value: value.value };
}
function configured(settings: OperationsSettings, draft: OperationsSettingsDraft, field: OperationsSecretField): boolean {
  if (draft.secrets[field].action === "CLEAR") return false;
  if (draft.secrets[field].action === "REPLACE") return Boolean(draft.secrets[field].value);
  return field === "webhook_url" ? settings.webhook.endpoint_configured : field === "webhook_signing_key" ? settings.webhook.signing_key_configured : field === "smtp_username" ? Boolean(settings.smtp?.username_configured) : Boolean(settings.smtp?.password_configured);
}
export function operationsSettingsPayload(settings: OperationsSettings, draft: OperationsSettingsDraft): OperationsSettingsUpdate | null {
  const updates = {} as Record<OperationsSecretField, OperationsSecretUpdate>;
  for (const field of OPERATIONS_SECRET_FIELDS) { const next = secret(draft, field); if (!next) return null; updates[field] = next; }
  if (draft.webhook_enabled && (!configured(settings, draft, "webhook_url") || !configured(settings, draft, "webhook_signing_key"))) return null;
  let smtp: OperationsSettingsUpdate["smtp"] = null;
  if (draft.smtp_present) {
    const input = draft.smtp, sender = mailbox(input.sender.trim());
    const raw = input.recipients.split(/\r?\n/).map(value => value.trim()).filter(Boolean), recipients = raw.map(mailbox);
    if (!input.host || input.host.length > 253 || /[\s/@\u0000-\u001f\u007f]/.test(input.host) || !Number.isInteger(input.port) || input.port < 1 || input.port > 65535 || !["SMTPS", "REQUIRED_STARTTLS"].includes(input.security) || !sender || recipients.some(value => value === null) || raw.length > 20 || new Set(recipients).size !== recipients.length) return null;
    if (input.enabled && (!recipients.length || !configured(settings, draft, "smtp_username") || !configured(settings, draft, "smtp_password"))) return null;
    smtp = { enabled: input.enabled, host: input.host, port: input.port, security: input.security, sender, recipients: recipients as string[] };
  } else if (configured(settings, draft, "smtp_username") || configured(settings, draft, "smtp_password")) return null;
  if (!validOperationsRules(draft.rules)) return null;
  return { expected_revision: settings.revision, webhook_enabled: draft.webhook_enabled, smtp, rules: copyRules(draft.rules), ...updates };
}
function errorResponse(cause: unknown): { status?: number; data?: { code?: number; symbol?: string; data?: OperationsTestReceipt } } | undefined {
  return (cause as { response?: { status?: number; data?: { code?: number; symbol?: string; data?: OperationsTestReceipt } } } | null)?.response;
}
interface Dependencies {
  subject: () => AccountSubject | null;
  get: (signal: AbortSignal) => Promise<OperationsSettings>;
  update: (payload: OperationsSettingsUpdate, signal: AbortSignal) => Promise<OperationsSettings>;
  test: (payload: OperationsTestInput, signal: AbortSignal) => Promise<OperationsTestReceipt>;
  requestId?: () => string;
}
function requestId(): string {
  const values = new Uint32Array(2); globalThis.crypto.getRandomValues(values);
  return (((BigInt(values[0]!) << 32n) | BigInt(values[1]!)) & 0x7fffffffffffffffn || 1n).toString();
}
export function createOperationsSettingsState(deps: Dependencies) {
  const settings = ref<OperationsSettings | null>(null), draft = ref<OperationsSettingsDraft | null>(null);
  const loading = ref(false), saving = ref(false), testing = ref(false), blocked = ref(false);
  const error = ref<OperationsSettingsError | null>(null), testReceipt = ref<OperationsTestReceipt | null>(null);
  const canWrite = computed(() => mayPerformUserOperation(deps.subject(), "SYSTEM_GOVERNANCE"));
  const valid = computed(() => settings.value !== null && draft.value !== null && operationsSettingsPayload(settings.value, draft.value) !== null);
  const dirty = computed(() => settings.value !== null && draft.value !== null && JSON.stringify(draft.value) !== JSON.stringify(operationsSettingsDraft(settings.value)));
  const generation = currentAccountGeneration(); let disposed = false, controller: AbortController | null = null;
  const current = (request: AbortController) => !disposed && !request.signal.aborted && generation === currentAccountGeneration() && canWrite.value;
  const wipeSecrets = () => { if (draft.value) draft.value.secrets = emptySecrets(); };
  async function load(): Promise<void> {
    if (disposed || !canWrite.value || saving.value || testing.value) return;
    controller?.abort(); const request = new AbortController(); controller = request; loading.value = true;
    settings.value = null; draft.value = null; error.value = null; testReceipt.value = null;
    try { const next = await deps.get(request.signal); if (!current(request)) return; settings.value = next; draft.value = operationsSettingsDraft(next); blocked.value = false; }
    catch { if (current(request)) { error.value = "loadFailed"; blocked.value = true; } }
    finally { if (current(request)) loading.value = false; }
  }
  async function save(): Promise<void> {
    if (disposed || !canWrite.value || blocked.value || loading.value || saving.value || testing.value || !settings.value || !draft.value || !dirty.value) return;
    const payload = operationsSettingsPayload(settings.value, draft.value); if (!payload) { error.value = "invalidInput"; return; }
    controller?.abort(); const request = new AbortController(); controller = request; saving.value = true; error.value = null; testReceipt.value = null;
    try { const saved = await deps.update(payload, request.signal); if (!current(request)) return; settings.value = saved; draft.value = operationsSettingsDraft(saved); }
    catch (cause) {
      if (!current(request)) return;
      const response = errorResponse(cause), data = response?.data;
      if (response?.status === 409 && data?.code === 1750 && data.symbol === "OPERATIONS_REVISION_CONFLICT") { error.value = "conflict"; blocked.value = true; }
      else if (response?.status === 503 && data?.code === 1751 && data.symbol === "OPERATIONS_UNAVAILABLE") error.value = "unavailable";
      else if (response?.status === 400) error.value = "invalidInput";
      else if (!response || (response.status ?? 0) >= 500 || data?.code === 1752) { error.value = "writeUnknown"; blocked.value = true; }
      else error.value = "saveFailed";
      wipeSecrets();
    } finally { if (current(request)) saving.value = false; }
  }
  async function sendTest(): Promise<void> {
    if (disposed || !canWrite.value || blocked.value || loading.value || saving.value || testing.value || !settings.value || dirty.value) return;
    controller?.abort(); const request = new AbortController(); controller = request; testing.value = true; error.value = null; testReceipt.value = null;
    const input = { expected_revision: settings.value.revision, request_id: (deps.requestId ?? requestId)() };
    try { const result = await deps.test(input, request.signal); if (current(request)) testReceipt.value = result; }
    catch (cause) {
      if (!current(request)) return;
      const response = errorResponse(cause), data = response?.data;
      if (response?.status === 409 && data?.code === 1753 && data.symbol === "NOTIFICATION_NOT_ADMITTED" && data.data?.request_id === input.request_id) { error.value = "notAdmitted"; testReceipt.value = data.data; }
      else if (response?.status === 409 && data?.code === 1750) { error.value = "conflict"; blocked.value = true; }
      else if (response?.status === 503 && data?.code === 1751) error.value = "unavailable";
      else if (!response || (response.status ?? 0) >= 500 || data?.code === 1752) { error.value = "testUnknown"; blocked.value = true; }
      else error.value = "testFailed";
    } finally { if (current(request)) testing.value = false; }
  }
  function dispose(): void {
    disposed = true; controller?.abort(); wipeSecrets(); settings.value = null; draft.value = null; testReceipt.value = null;
    error.value = null; loading.value = false; saving.value = false; testing.value = false; blocked.value = false; stopScope();
  }
  const stopScope = onAccountScopeChange(dispose);
  return { settings, draft, loading, saving, testing, blocked, error, testReceipt, canWrite, valid, dirty, load, save, sendTest, dispose };
}
