import { ref, shallowRef } from "vue";
import type {
  ExactRuleDraft,
  HashConfig,
  PolicyDraft,
  SelfSensitiveContentView,
  SensitiveLimits,
  SensitivePreview,
  WarningCode,
} from "../../services/types/selfSensitiveContent.ts";

export const utf8Bytes = (text: string): number =>
  new TextEncoder().encode(text).length;
export const defaultHash = (): HashConfig => ({
  prefix: "",
  suffix: "",
  digest_length: 16,
});
export const newExactRule = (): ExactRuleDraft => ({
  id: null,
  original: "",
  enabled: true,
  action: "REPLACE",
  replacement: { mode: "HASH", ...defaultHash() },
});
export function copyDraft(draft: PolicyDraft): PolicyDraft {
  return {
    presets: draft.presets.map((r) => ({ ...r, hash: { ...r.hash } })),
    exact_rules: draft.exact_rules.map((r) => ({
      id: r.id,
      original: r.original,
      enabled: r.enabled,
      action: r.action,
      replacement: { ...r.replacement },
    })),
    excluded_provider_ids: [...draft.excluded_provider_ids],
  };
}
export function effectiveAffixes(
  hash: HashConfig,
  prefix: string,
  suffix: string,
): [string, string] {
  return hash.prefix === "" && hash.suffix === ""
    ? [prefix, suffix]
    : [hash.prefix, hash.suffix];
}
export type DraftError =
  | "EMPTY"
  | "SHORT_ASCII"
  | "ORIGINAL_BYTES"
  | "TARGET_BYTES"
  | "AFFIX_BYTES"
  | "DUPLICATE"
  | "CAPACITY"
  | "DIGEST";
function textError(
  text: string,
  max: number,
  field: "ORIGINAL_BYTES" | "TARGET_BYTES",
): DraftError | null {
  if (!text.length) return "EMPTY";
  if (utf8Bytes(text) > max) return field;
  if (/^[A-Za-z0-9]+$/.test(text) && text.length < 8) return "SHORT_ASCII";
  return null;
}
export function validateHash(
  hash: HashConfig,
  limits: SensitiveLimits,
  defaultPrefix: string,
  defaultSuffix: string,
): DraftError | null {
  if (!limits.digest_lengths.includes(hash.digest_length)) return "DIGEST";
  if (
    utf8Bytes(hash.prefix) > limits.affix_bytes ||
    utf8Bytes(hash.suffix) > limits.affix_bytes
  )
    return "AFFIX_BYTES";
  const [prefix, suffix] = effectiveAffixes(hash, defaultPrefix, defaultSuffix);
  return utf8Bytes(prefix) + hash.digest_length + utf8Bytes(suffix) >
    limits.target_bytes
    ? "TARGET_BYTES"
    : null;
}
export function validateExact(
  rule: ExactRuleDraft,
  rules: ExactRuleDraft[],
  index: number,
  limits: SensitiveLimits,
): DraftError | null {
  const error = textError(
    rule.original,
    limits.exact_text_bytes,
    "ORIGINAL_BYTES",
  );
  if (error) return error;
  if (
    rules.some((other, at) => at !== index && other.original === rule.original)
  )
    return "DUPLICATE";
  return rule.replacement.mode === "CUSTOM"
    ? textError(rule.replacement.text, limits.target_bytes, "TARGET_BYTES")
    : validateHash(
        rule.replacement,
        limits,
        limits.exact_default_prefix,
        limits.default_suffix,
      );
}
export function validateDraft(
  draft: PolicyDraft,
  view: SelfSensitiveContentView,
): DraftError | null {
  if (draft.exact_rules.length > view.limits.exact_rules) return "CAPACITY";
  for (const rule of draft.presets) {
    const descriptor = view.catalog.find((p) => p.rule_id === rule.rule_id);
    if (!descriptor) return "DIGEST";
    const error = validateHash(
      rule.hash,
      view.limits,
      descriptor.default_prefix,
      descriptor.default_suffix,
    );
    if (error) return error;
  }
  for (let index = 0; index < draft.exact_rules.length; index++) {
    const error = validateExact(
      draft.exact_rules[index]!,
      draft.exact_rules,
      index,
      view.limits,
    );
    if (error) return error;
  }
  return null;
}
/** Advisory only: the backend remains the authority for validation and matching. */
export function textWarnings(text: string): WarningCode[] {
  if (!text) return [];
  const chars = [...text],
    result: WarningCode[] = [];
  if (chars.length < 8) result.push("SHORT_UNICODE");
  if (/^\p{White_Space}+$/u.test(text)) result.push("ALL_WHITESPACE");
  if (new Set(chars).size <= 2) result.push("FEW_DISTINCT_CHARACTERS");
  if (/^\p{Alphabetic}+$/u.test(text)) result.push("ALL_LETTERS");
  if (/^\p{N}+$/u.test(text)) result.push("ALL_DIGITS");
  return result;
}

/** Page-owned, never a store. Tickets reject responses after clear or preview edits. */
export function createEphemeralPolicyState() {
  const view = shallowRef<SelfSensitiveContentView | null>(null);
  const draft = ref<PolicyDraft | null>(null);
  const preview = shallowRef<SensitivePreview | null>(null);
  let generation = 0,
    previewGeneration = 0;
  return {
    view,
    draft,
    preview,
    epoch: () => generation,
    current: (ticket: number) => ticket === generation,
    clear: () => {
      generation++;
      previewGeneration++;
      view.value = null;
      draft.value = null;
      preview.value = null;
    },
    accept: (result: SelfSensitiveContentView, ticket: number): boolean => {
      if (ticket !== generation) return false;
      view.value = result;
      draft.value = copyDraft(result.policy);
      preview.value = null;
      previewGeneration++;
      return true;
    },
    invalidatePreview: () => {
      preview.value = null;
      previewGeneration++;
    },
    previewTicket: () => ({ generation, previewGeneration }),
    acceptPreview: (
      result: SensitivePreview,
      ticket: { generation: number; previewGeneration: number },
    ): boolean => {
      if (
        ticket.generation !== generation ||
        ticket.previewGeneration !== previewGeneration
      )
        return false;
      preview.value = result;
      return true;
    },
  };
}
export type SaveResult =
  | { kind: "SAVED" | "CONFLICT" | "UNCERTAIN"; view: SelfSensitiveContentView }
  | { kind: "INVALID" | "READBACK_FAILED" | "SUPERSEDED" };
/** One PUT only. Any uncertain write is resolved by a fresh GET, never replayed. */
export async function resolvePolicySave(
  expectedRevision: number,
  draft: PolicyDraft,
  dependencies: {
    save: (
      revision: number,
      draft: PolicyDraft,
    ) => Promise<SelfSensitiveContentView>;
    read: () => Promise<SelfSensitiveContentView>;
    current: () => boolean;
  },
): Promise<SaveResult> {
  try {
    const view = await dependencies.save(expectedRevision, copyDraft(draft));
    return dependencies.current()
      ? { kind: "SAVED", view }
      : { kind: "SUPERSEDED" };
  } catch (error) {
    if (!dependencies.current()) return { kind: "SUPERSEDED" };
    const status = (error as { response?: { status?: number } })?.response
      ?.status;
    if (status === 400 || status === 413 || status === 422)
      return { kind: "INVALID" };
    try {
      const view = await dependencies.read();
      return dependencies.current()
        ? { kind: status === 409 ? "CONFLICT" : "UNCERTAIN", view }
        : { kind: "SUPERSEDED" };
    } catch {
      return dependencies.current()
        ? { kind: "READBACK_FAILED" }
        : { kind: "SUPERSEDED" };
    }
  }
}
