import type {
  FxRateFact,
  FxRateStatus,
  FxStatePair,
  FxSourceHealth,
  ManualFxRatePayload,
} from "@/services/types";

const MAX_I64 = 9_223_372_036_854_775_807n;

export type FxRateInputErrorCode =
  | "STATE_REQUIRED"
  | "RATE_REQUIRED"
  | "RATE_INVALID"
  | "RATE_TOO_PRECISE"
  | "RATE_TOO_LARGE"
  | "RATE_POSITIVE"
  | "REASON_TOO_LONG";

export class FxRateInputError extends Error {
  readonly code: FxRateInputErrorCode;

  constructor(code: FxRateInputErrorCode) {
    super(code);
    this.code = code;
  }
}

export const FX_SOURCE_HEALTHS: FxSourceHealth[] = [
  "MISSING",
  "NOT_REFRESHED",
  "HEALTHY",
  "STALE",
  "FETCH_FAILED",
  "MANUAL_OVERRIDE",
  "DISABLED",
];

export function buildFxHealthView(health: FxSourceHealth) {
  const attention =
    health === "MISSING" ||
    health === "STALE" ||
    health === "FETCH_FAILED" ||
    health === "MANUAL_OVERRIDE";
  return {
    health,
    attention,
    labelKey: `fxRatePage.health.${health}.label`,
    descriptionKey: `fxRatePage.health.${health}.description`,
    badgeClass:
      health === "FETCH_FAILED"
        ? "border-red-200 bg-red-50 text-red-700"
        : attention
          ? "border-amber-200 bg-amber-50 text-amber-800"
          : "border-gray-200 bg-gray-50 text-gray-700",
  };
}

export function parseFxRatePicos(raw: string): string {
  const value = raw.trim();
  if (!value) throw new FxRateInputError("RATE_REQUIRED");
  const match = /^(0|[1-9]\d*)(?:\.(\d+))?$/.exec(value);
  if (!match) throw new FxRateInputError("RATE_INVALID");
  const fraction = match[2] ?? "";
  if (fraction.length > 12) throw new FxRateInputError("RATE_TOO_PRECISE");
  const picos =
    BigInt(match[1]) * 1_000_000_000_000n +
    BigInt(fraction.padEnd(12, "0") || "0");
  if (picos === 0n) throw new FxRateInputError("RATE_POSITIVE");
  if (picos > MAX_I64) throw new FxRateInputError("RATE_TOO_LARGE");
  return picos.toString();
}

export function fxStatePair(status: FxRateStatus): FxStatePair {
  if (!Number.isSafeInteger(status.revision) || status.revision < 0 ||
      (status.current_fact_id !== null && (!Number.isSafeInteger(status.current_fact_id) || status.current_fact_id <= 0))) {
    throw new FxRateInputError("STATE_REQUIRED");
  }
  return { expected_revision: status.revision, expected_fact_id: status.current_fact_id };
}

export function fxAvailability(status: FxRateStatus) {
  return {
    blocked: status.current_fact_id === null,
    descriptionKey: status.current_fact_id === null
      ? "fxRatePage.availability.initialize"
      : status.last_error_code !== null
        ? "fxRatePage.availability.retainedAfterFailure"
        : status.health === "NOT_REFRESHED"
          ? "fxRatePage.availability.notRefreshed"
          : "fxRatePage.availability.ready",
  };
}

export function buildManualFxRatePayload(input: {
  expected: FxStatePair;
  rate: string;
  reason: string;
}): ManualFxRatePayload {
  const reason = input.reason.trim();
  if ([...reason].length > 500) throw new FxRateInputError("REASON_TOO_LONG");
  return {
    ...input.expected,
    rate_picos: parseFxRatePicos(input.rate),
    ...(reason ? { reason } : {}),
  };
}

export function formatFxRatio(numerator: string, denominator: string): string {
  return `${numerator} / ${denominator}`;
}

export function formatFxDecimal(
  numerator: string,
  denominator: string,
  maximumFractionDigits = 12,
): string {
  if (
    !/^-?\d+$/.test(numerator) ||
    !/^-?\d+$/.test(denominator) ||
    !Number.isSafeInteger(maximumFractionDigits) ||
    maximumFractionDigits < 0
  ) {
    return "—";
  }

  const numeratorValue = BigInt(numerator);
  const denominatorValue = BigInt(denominator);
  if (denominatorValue === 0n) return "—";
  const negative = (numeratorValue < 0n) !== (denominatorValue < 0n);
  const absoluteNumerator = numeratorValue < 0n ? -numeratorValue : numeratorValue;
  const absoluteDenominator = denominatorValue < 0n ? -denominatorValue : denominatorValue;
  const whole = absoluteNumerator / absoluteDenominator;
  let remainder = absoluteNumerator % absoluteDenominator;
  let fraction = "";

  for (let index = 0; index < maximumFractionDigits && remainder !== 0n; index += 1) {
    remainder *= 10n;
    fraction += (remainder / absoluteDenominator).toString();
    remainder %= absoluteDenominator;
  }

  fraction = fraction.replace(/0+$/, "");
  const truncated = remainder !== 0n;
  return `${negative ? "-" : ""}${whole}${fraction ? `.${fraction}` : ""}${truncated ? "…" : ""}`;
}

export function fxSourceLabelKey(source: FxRateFact["source"]): `fxRatePage.sources.${FxRateFact["source"]}` {
  return `fxRatePage.sources.${source}`;
}

export function getFxHttpErrorCode(error: unknown): number | null {
  if (!error || typeof error !== "object") return null;
  const response = (error as { response?: { data?: unknown } }).response;
  const data = response?.data;
  if (!data || typeof data !== "object" || !("code" in data)) return null;
  const code = (data as { code?: unknown }).code;
  return typeof code === "number" ? code : null;
}

export function safeFxProviderErrorKey(code: string | null): string | null {
  switch (code) {
    case "PROVIDER_REGISTRY_INVALID":
    case "PROVIDER_UNAVAILABLE":
    case "FETCH_TIMEOUT":
    case "FETCH_TRANSPORT":
    case "FETCH_REDIRECT":
    case "FETCH_HTTP_STATUS":
    case "FETCH_CONTENT_TYPE":
    case "FETCH_CONTENT_ENCODING":
    case "FETCH_BODY_TOO_LARGE":
    case "FETCH_BODY":
    case "PARSE_CSV":
    case "PARSE_LIMIT":
    case "PARSE_RATE":
    case "PARSE_TARGET_MISSING":
    case "NORMALIZE_FACT":
    case "PERSISTENCE":
      return `fxRatePage.providerErrors.${code}`;
    default:
      return code ? "fxRatePage.providerErrors.UNKNOWN" : null;
  }
}

export function committedFxSourceRevision(error: unknown): number | null {
  if (!error || typeof error !== "object") return null;
  const response = (error as { response?: { status?: unknown; data?: unknown } }).response;
  if (response?.status !== 503 || !response.data || typeof response.data !== "object") return null;
  const data = response.data as { code?: unknown; symbol?: unknown; committed?: unknown; resource?: { type?: unknown; revision?: unknown } };
  if (data.code !== 1527 || data.symbol !== "FX_SOURCE_COMMITTED_FOLLOWUP_FAILED" || data.committed !== true
    || data.resource?.type !== "FX_SOURCE") return null;
  const revision = data.resource.revision;
  return typeof revision === "number" && Number.isSafeInteger(revision) && revision >= 0 ? revision : null;
}
