import type {
  AccountCurrency,
  CreditAdjustmentOperation,
  CreditAdjustmentPayload,
  CreditReplenishmentInterval,
  CreditReplenishmentMode,
  CreditReplenishmentPlan,
  CreditReplenishmentPlanCreatePayload,
  CreditReplenishmentPlanPayload,
} from "@/services/types";

export const MAX_MANAGER_AMOUNT_MICROS = 9_223_372_036_854;
const CANONICAL_OPERATION_ID =
  /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

export type CreditMoneyValidationCode =
  | "REQUIRED"
  | "FORMAT"
  | "TOO_LARGE"
  | "MUST_BE_POSITIVE";

export class CreditMoneyValidationError extends Error {
  readonly code: CreditMoneyValidationCode;

  constructor(code: CreditMoneyValidationCode) {
    super(code);
    this.code = code;
  }
}

export interface CreditPlanDraft {
  mode: CreditReplenishmentMode;
  interval: CreditReplenishmentInterval;
  grantAmount: string;
  capAmount: string;
  targetAmount: string;
}

export function emptyCreditPlanDraft(): CreditPlanDraft {
  return {
    mode: "FIXED_GRANT",
    interval: "MONTHLY",
    grantAmount: "",
    capAmount: "",
    targetAmount: "",
  };
}

export function parseCreditMoneyInput(
  input: string,
  options: { allowZero?: boolean } = {},
): number {
  const value = input.trim();
  if (!value) throw new CreditMoneyValidationError("REQUIRED");

  const match = /^(0|[1-9]\d*)(?:\.(\d{1,6}))?$/.exec(value);
  if (!match) throw new CreditMoneyValidationError("FORMAT");

  const whole = BigInt(match[1]);
  const fraction = BigInt((match[2] ?? "").padEnd(6, "0") || "0");
  const micros = whole * 1_000_000n + fraction;
  if (micros > BigInt(MAX_MANAGER_AMOUNT_MICROS)) {
    throw new CreditMoneyValidationError("TOO_LARGE");
  }
  if (!options.allowZero && micros === 0n) {
    throw new CreditMoneyValidationError("MUST_BE_POSITIVE");
  }
  return Number(micros);
}

export function formatCreditMicros(
  micros: number,
  subMicroNonzero = false,
): string {
  if (!Number.isSafeInteger(micros)) return "—";
  if (micros === 0 && subMicroNonzero) return "<0.000001";

  const value = BigInt(micros);
  const negative = value < 0n;
  const absolute = negative ? -value : value;
  const whole = absolute / 1_000_000n;
  const fraction = (absolute % 1_000_000n)
    .toString()
    .padStart(6, "0")
    .replace(/0+$/, "");
  return `${negative ? "-" : ""}${whole}${fraction ? `.${fraction}` : ""}`;
}

export function formatCreditAmount(
  micros: number,
  currency: AccountCurrency,
  subMicroNonzero = false,
): string {
  return `${currency} ${formatCreditMicros(micros, subMicroNonzero)}`;
}

export function planDraftFromPlan(
  plan: CreditReplenishmentPlan | null,
): CreditPlanDraft {
  if (!plan) return emptyCreditPlanDraft();
  return {
    mode: plan.mode,
    interval: plan.interval,
    grantAmount:
      plan.grant_amount_micros === null
        ? ""
        : formatCreditMicros(plan.grant_amount_micros),
    capAmount:
      plan.cap_amount_micros === null
        ? ""
        : formatCreditMicros(plan.cap_amount_micros),
    targetAmount:
      plan.target_amount_micros === null
        ? ""
        : formatCreditMicros(plan.target_amount_micros),
  };
}

export function buildCreditPlanPayload(
  draft: CreditPlanDraft,
): CreditReplenishmentPlanCreatePayload {
  if (draft.mode === "FIXED_GRANT") {
    const grant = parseCreditMoneyInput(draft.grantAmount);
    const cap = parseCreditMoneyInput(draft.capAmount);
    if (cap < grant) throw new Error("CAP_BELOW_GRANT");
    return {
      mode: draft.mode,
      interval: draft.interval,
      grant_amount_micros: grant,
      cap_amount_micros: cap,
      target_amount_micros: null,
    };
  }
  return {
    mode: draft.mode,
    interval: draft.interval,
    grant_amount_micros: null,
    cap_amount_micros: null,
    target_amount_micros: parseCreditMoneyInput(draft.targetAmount),
  };
}

export function buildCreditPlanUpdatePayload(
  draft: CreditPlanDraft,
  expectedRevision: number,
): CreditReplenishmentPlanPayload {
  return { expected_revision: expectedRevision, ...buildCreditPlanPayload(draft) };
}

export function newCreditOperationId(): string {
  return globalThis.crypto.randomUUID();
}

export function buildCreditAdjustmentPayload(input: {
  operationId: string;
  operation: CreditAdjustmentOperation;
  amount: string;
  reason: string;
}): CreditAdjustmentPayload {
  if (!CANONICAL_OPERATION_ID.test(input.operationId)) {
    throw new Error("OPERATION_ID_INVALID");
  }
  const reason = input.reason.trim();
  if (!reason) throw new Error("REASON_REQUIRED");
  if ([...reason].length > 500) throw new Error("REASON_TOO_LONG");
  return {
    operation_id: input.operationId,
    operation: input.operation,
    amount_micros: parseCreditMoneyInput(input.amount, {
      allowZero: input.operation === "SET_TO",
    }),
    reason,
  };
}

export function isCreditRevisionConflict(error: unknown): boolean {
  if (!error || typeof error !== "object") return false;
  const response = (error as { response?: { status?: number; data?: unknown } }).response;
  if (response?.status === 409) return true;
  const data = response?.data;
  return Boolean(
    data &&
      typeof data === "object" &&
      "code" in data &&
      (data as { code?: unknown }).code === 1529,
  );
}
