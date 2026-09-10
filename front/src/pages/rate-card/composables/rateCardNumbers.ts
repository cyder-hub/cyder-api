import type { PricingPayload } from "../../../services/types/rateCards";

export type RateCardNumberErrorCode =
  | "EMPTY"
  | "INVALID_FORMAT"
  | "NEGATIVE"
  | "TOO_PRECISE"
  | "OUT_OF_RANGE"
  | "UNSAFE_INTEGER";

export class RateCardNumberError extends Error {
  readonly code: RateCardNumberErrorCode;

  constructor(code: RateCardNumberErrorCode, message: string) {
    super(message);
    this.name = "RateCardNumberError";
    this.code = code;
  }
}

interface IntegerBounds {
  min?: number;
  max?: number;
}

function assertSafeBound(value: number, name: string): void {
  if (!Number.isSafeInteger(value)) {
    throw new RateCardNumberError(
      "UNSAFE_INTEGER",
      `${name} must be a safe integer`,
    );
  }
}

export function parseSafeInteger(
  raw: string,
  bounds: IntegerBounds = { min: 0 },
): number {
  const value = raw.trim();
  if (!value) {
    throw new RateCardNumberError("EMPTY", "A value is required");
  }
  if (value.startsWith("-")) {
    throw new RateCardNumberError("NEGATIVE", "Negative values are not allowed");
  }
  if (!/^\d+$/.test(value)) {
    throw new RateCardNumberError(
      "INVALID_FORMAT",
      "Enter a whole number without signs, separators, or exponents",
    );
  }
  const parsed = Number(value);
  if (!Number.isSafeInteger(parsed)) {
    throw new RateCardNumberError(
      "UNSAFE_INTEGER",
      "The value exceeds JavaScript's safe integer range",
    );
  }
  if (bounds.min !== undefined && parsed < bounds.min) {
    throw new RateCardNumberError(
      "OUT_OF_RANGE",
      `The value must be at least ${bounds.min}`,
    );
  }
  if (bounds.max !== undefined && parsed > bounds.max) {
    throw new RateCardNumberError(
      "OUT_OF_RANGE",
      `The value must be at most ${bounds.max}`,
    );
  }
  return parsed;
}

export function parseScaledNonNegativeInteger(
  raw: string,
  decimalPlaces: number,
  max = Number.MAX_SAFE_INTEGER,
): number {
  assertSafeBound(decimalPlaces, "decimalPlaces");
  assertSafeBound(max, "max");
  if (decimalPlaces < 0 || decimalPlaces > 15 || max < 0) {
    throw new RateCardNumberError(
      "OUT_OF_RANGE",
      "Scale must be between 0 and 15 and maximum must be non-negative",
    );
  }

  const value = raw.trim();
  if (!value) {
    throw new RateCardNumberError("EMPTY", "A value is required");
  }
  if (value.startsWith("-")) {
    throw new RateCardNumberError("NEGATIVE", "Negative values are not allowed");
  }
  const match = /^(\d+)(?:\.(\d+))?$/.exec(value);
  if (!match) {
    throw new RateCardNumberError(
      "INVALID_FORMAT",
      "Enter a plain decimal without signs, separators, or exponents",
    );
  }
  const fraction = match[2] ?? "";
  if (fraction.length > decimalPlaces) {
    throw new RateCardNumberError(
      "TOO_PRECISE",
      `At most ${decimalPlaces} decimal places are allowed`,
    );
  }

  const whole = (match[1] ?? "0").replace(/^0+(?=\d)/, "");
  const scaledDigits = `${whole}${fraction.padEnd(decimalPlaces, "0")}`.replace(
    /^0+(?=\d)/,
    "",
  );
  const parsed = Number(scaledDigits);
  if (!Number.isSafeInteger(parsed)) {
    throw new RateCardNumberError(
      "UNSAFE_INTEGER",
      "The scaled value exceeds JavaScript's safe integer range",
    );
  }
  if (parsed > max) {
    throw new RateCardNumberError(
      "OUT_OF_RANGE",
      `The scaled value must be at most ${max}`,
    );
  }
  return parsed;
}

export function formatScaledInteger(
  value: number,
  decimalPlaces: number,
): string {
  assertSafeBound(value, "value");
  assertSafeBound(decimalPlaces, "decimalPlaces");
  if (value < 0 || decimalPlaces < 0) {
    throw new RateCardNumberError(
      "OUT_OF_RANGE",
      "Only non-negative scaled values are supported",
    );
  }
  if (decimalPlaces === 0) return String(value);

  const digits = String(value).padStart(decimalPlaces + 1, "0");
  const integerPart = digits.slice(0, -decimalPlaces);
  const fraction = digits.slice(-decimalPlaces).replace(/0+$/, "");
  return fraction ? `${integerPart}.${fraction}` : integerPart;
}

export const parsePicoAmount = (raw: string): number =>
  parseScaledNonNegativeInteger(raw, 12);

export const formatPicoAmount = (value: number): string =>
  formatScaledInteger(value, 12);

export const parseFactorPpm = (raw: string): number =>
  parseScaledNonNegativeInteger(raw, 6, 10_000_000);

export const formatFactorPpm = (value: number): string =>
  formatScaledInteger(value, 6);

export const parsePercentPpm = (raw: string): number =>
  parseScaledNonNegativeInteger(raw, 4, 10_000_000);

export const formatPercentPpm = (value: number): string =>
  formatScaledInteger(value, 4);

export function parseMinuteOfDay(
  raw: string,
  allowEndOfDay = false,
): number {
  const match = /^(\d{1,2}):(\d{2})$/.exec(raw.trim());
  if (!match) {
    throw new RateCardNumberError(
      "INVALID_FORMAT",
      "Time must use HH:MM",
    );
  }
  const hour = Number(match[1]);
  const minute = Number(match[2]);
  if (allowEndOfDay && hour === 24 && minute === 0) return 1_440;
  if (hour > 23 || minute > 59) {
    throw new RateCardNumberError(
      "OUT_OF_RANGE",
      "Time must be between 00:00 and 23:59",
    );
  }
  return hour * 60 + minute;
}

export function formatMinuteOfDay(
  value: number,
  allowEndOfDay = false,
): string {
  assertSafeBound(value, "minute");
  if (allowEndOfDay && value === 1_440) return "24:00";
  if (value < 0 || value > 1_439) {
    throw new RateCardNumberError(
      "OUT_OF_RANGE",
      "Minute must be between 0 and 1439",
    );
  }
  const hour = Math.floor(value / 60);
  const minute = value % 60;
  return `${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}`;
}

export function requireSafeApiInteger(
  value: number,
  field: string,
  bounds: IntegerBounds = {},
): number {
  if (!Number.isSafeInteger(value)) {
    throw new RateCardNumberError(
      "UNSAFE_INTEGER",
      `${field} cannot be edited because it is outside JavaScript's safe integer range`,
    );
  }
  if (bounds.min !== undefined && value < bounds.min) {
    throw new RateCardNumberError(
      "OUT_OF_RANGE",
      `${field} is below ${bounds.min}`,
    );
  }
  if (bounds.max !== undefined && value > bounds.max) {
    throw new RateCardNumberError(
      "OUT_OF_RANGE",
      `${field} is above ${bounds.max}`,
    );
  }
  return value;
}

export interface EditableIntegerIssue {
  path: string;
  code: RateCardNumberErrorCode;
  message: string;
}

export function validatePricingPayloadIntegers(
  pricing: PricingPayload,
): EditableIntegerIssue[] {
  const issues: EditableIntegerIssue[] = [];
  const check = (value: number, path: string, bounds: IntegerBounds) => {
    try {
      requireSafeApiInteger(value, path, bounds);
    } catch (error) {
      const numberError = error as RateCardNumberError;
      issues.push({
        path,
        code: numberError.code,
        message: numberError.message,
      });
    }
  };

  const profiles = pricing.standard
    ? [{ profile: pricing.standard, path: "standard" }]
    : pricing.scheduled
      ? [
          { profile: pricing.scheduled.default_profile, path: "scheduled.default_profile" },
          { profile: pricing.scheduled.alternate_profile, path: "scheduled.alternate_profile" },
        ]
      : [];
  const bands = profiles.flatMap(({ profile, path }) => [
    { band: profile.base, path: `${path}.base` },
    ...profile.tiers.map((band, index) => ({ band, path: `${path}.tiers[${index}]` })),
  ]);
  bands.forEach(({ band, path: bandPath }) => {
    check(band.min_total_input_tokens, `${bandPath}.min_total_input_tokens`, {
      min: 0,
    });
    band.items.forEach((item, itemIndex) => {
      check(item.amount_picos, `${bandPath}.items[${itemIndex}].amount_picos`, {
        min: 0,
      });
      check(
        item.pricing_quantity,
        `${bandPath}.items[${itemIndex}].pricing_quantity`,
        { min: 1 },
      );
    });
  });
  pricing.scheduled?.windows.forEach((window, index) => {
    check(window.start_minute, `scheduled.windows[${index}].start_minute`, {
      min: 0,
      max: 1_439,
    });
    check(window.end_minute, `scheduled.windows[${index}].end_minute`, {
      min: 1,
      max: 1_440,
    });
  });
  return issues;
}
