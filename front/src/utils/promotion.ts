const PROMOTION_MULTIPLIER_PATTERN = /^(0(?:\.[0-9]{1,6})?|1(?:\.0{1,6})?)$/;
const DISCOUNT_PERCENT_PATTERN = /^(?:0|[1-9][0-9]?|100)(?:\.[0-9]{1,4})?$/;
const ONE_PPM = 1_000_000;

export type PromotionPercentErrorCode =
  | "EMPTY"
  | "INVALID_FORMAT"
  | "OUT_OF_RANGE";

export class PromotionPercentError extends Error {
  readonly code: PromotionPercentErrorCode;

  constructor(code: PromotionPercentErrorCode, message: string) {
    super(message);
    this.name = "PromotionPercentError";
    this.code = code;
  }
}

function canonicalScaledInteger(value: number, places: number): string {
  const digits = String(value).padStart(places + 1, "0");
  const whole = digits.slice(0, -places);
  const fraction = digits.slice(-places).replace(/0+$/, "");
  return fraction ? `${whole}.${fraction}` : whole;
}

function multiplierToPpm(multiplier: string): number {
  const value = multiplier.trim();
  if (!PROMOTION_MULTIPLIER_PATTERN.test(value)) {
    throw new PromotionPercentError(
      "INVALID_FORMAT",
      "Promotion multiplier must be a decimal string between 0 and 1",
    );
  }
  const [whole, fraction = ""] = value.split(".");
  return Number(`${whole}${fraction.padEnd(6, "0")}`);
}

export function multiplierToDiscountPercent(multiplier: string): string {
  return canonicalScaledInteger(ONE_PPM - multiplierToPpm(multiplier), 4);
}

export function discountPercentToMultiplier(percent: string): string {
  const value = percent.trim();
  if (!value) {
    throw new PromotionPercentError("EMPTY", "A discount percentage is required");
  }
  if (!DISCOUNT_PERCENT_PATTERN.test(value)) {
    throw new PromotionPercentError(
      "INVALID_FORMAT",
      "Discount percentage must be a decimal string between 0 and 100",
    );
  }
  const [whole, fraction = ""] = value.split(".");
  const discountPpm = Number(`${whole}${fraction.padEnd(4, "0")}`);
  if (discountPpm > ONE_PPM) {
    throw new PromotionPercentError(
      "OUT_OF_RANGE",
      "Discount percentage must be between 0 and 100",
    );
  }
  return canonicalScaledInteger(ONE_PPM - discountPpm, 6);
}
