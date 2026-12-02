const PICOS_PER_UNIT = 1_000_000_000_000n;

export function formatPicoAmountString(
  amountPicos: string | null | undefined,
  currency?: string | null,
): string | null {
  if (amountPicos == null || !/^-?\d+$/.test(amountPicos)) return null;
  const integer = BigInt(amountPicos);
  const sign = integer < 0n ? "-" : "";
  const absolute = integer < 0n ? -integer : integer;
  const whole = absolute / PICOS_PER_UNIT;
  const fraction = (absolute % PICOS_PER_UNIT).toString().padStart(12, "0").replace(/0+$/, "");
  const decimal = `${sign}${whole}${fraction ? `.${fraction}` : ""}`;
  return currency ? `${currency} ${decimal}` : decimal;
}

export function picosToChartNumber(amountPicos: string | null): number | null {
  if (amountPicos == null || !/^-?\d+$/.test(amountPicos)) return null;
  const value = Number(amountPicos) / Number(PICOS_PER_UNIT);
  return Number.isFinite(value) ? value : null;
}

export function formatIntegerString(value: string | null | undefined, locale?: string): string | null {
  if (value == null || !/^-?\d+$/.test(value)) return null;
  return new Intl.NumberFormat(locale).format(BigInt(value));
}

/** Decimal SI units; keep arithmetic exact even beyond JavaScript's safe integers. */
function compactCount(value: string | number | bigint | null | undefined, minimumUnit: "K" | "M", locale?: string): string | null {
  if (value == null || !/^\d+$/.test(String(value))) return null;
  const count = BigInt(value);
  const units = [[1_000_000_000_000n, "T"], [1_000_000_000n, "B"], [1_000_000n, "M"], ...(minimumUnit === "K" ? [[1_000n, "K"] as const] : [])] as const;
  const [divisor, unit] = units.find(([threshold]) => count >= threshold) ?? [1n, ""];
  const thousandths = (count * 1000n + divisor / 2n) / divisor;
  const whole = formatIntegerString(String(thousandths / 1000n), locale)!;
  const decimal = new Intl.NumberFormat(locale).formatToParts(1.1).find(part => part.type === "decimal")?.value ?? ".";
  const fraction = String(thousandths % 1000n).padStart(3, "0").replace(/0+$/, "");
  return `${whole}${fraction ? decimal + fraction : ""}${unit ? `${minimumUnit === "K" ? " " : ""}${unit}` : ""}`;
}

export function formatTokenCount(value: string | number | bigint | null | undefined, locale?: string): string | null {
  return compactCount(value, "K", locale);
}

export function formatRequestCount(value: string | number | bigint | null | undefined, locale?: string): string | null {
  return compactCount(value, "M", locale);
}

/** Aggregate money is rounded in picos; per-model and per-request money stays exact. */
export function formatAggregatePicoAmount(amountPicos: string | null | undefined, currency?: string | null): string | null {
  if (amountPicos == null || !/^-?\d+$/.test(amountPicos)) return null;
  const value = BigInt(amountPicos);
  const absolute = value < 0n ? -value : value;
  const thousandths = (absolute + 500_000_000n) / 1_000_000_000n;
  const amount = `${value < 0n && thousandths > 0n ? "-" : ""}${thousandths / 1000n}.${String(thousandths % 1000n).padStart(3, "0")}`;
  return currency ? `${currency} ${amount}` : amount;
}

export function formatAggregateDecimalAmount(value: string | null | undefined, currency?: string | null): string | null {
  if (value == null || !/^-?\d+(?:\.\d{1,28})?$/.test(value)) return null;
  const [whole, fraction = ""] = value.replace(/^-/, "").split(".");
  const thousandths = BigInt(whole!) * 1000n + BigInt(fraction.padEnd(3, "0").slice(0, 3)) + (fraction.length > 3 && fraction[3]! >= "5" ? 1n : 0n);
  const amount = `${value.startsWith("-") && thousandths > 0n ? "-" : ""}${thousandths / 1000n}.${String(thousandths % 1000n).padStart(3, "0")}`;
  return currency ? `${currency} ${amount}` : amount;
}

/** Native point units retain every significant digit, including sub-pico fractions. */
export function formatExactDecimalAmount(value: string | null | undefined): string | null {
  if (value == null || !/^-?\d+(?:\.\d{1,28})?$/.test(value)) return null;
  const [whole, fraction = ""] = value.replace(/^-/, "").split(".");
  const digits = fraction.replace(/0+$/, "");
  const integer = BigInt(whole!).toString();
  return `${value.startsWith("-") && (integer !== "0" || digits) ? "-" : ""}${integer}${digits ? `.${digits}` : ""}`;
}

export function formatSeconds(milliseconds: string | number | null | undefined, samples: string | number = 1): string | null {
  if (milliseconds == null || !/^\d+$/.test(String(milliseconds)) || !/^\d+$/.test(String(samples)) || BigInt(samples) === 0n) return null;
  const roundedMs = (BigInt(milliseconds) * 2n + BigInt(samples)) / (2n * BigInt(samples));
  const fraction = String(roundedMs % 1000n).padStart(3, "0").replace(/0+$/, "");
  return `${roundedMs / 1000n}${fraction ? `.${fraction}` : ""}`;
}

export function formatTps(value: number | string | null | undefined): string | null {
  if (value == null || !Number.isFinite(Number(value)) || Number(value) < 0) return null;
  return Number(value).toFixed(2).replace(/\.?0+$/, "");
}

export function formatRatioPercent(
  numerator: string | null | undefined,
  denominator: string | null | undefined,
  fractionalDigits = 1,
): string | null {
  if (!numerator || !denominator || !/^\d+$/.test(numerator) || !/^\d+$/.test(denominator)) {
    return null;
  }
  if (!Number.isInteger(fractionalDigits) || fractionalDigits < 0 || fractionalDigits > 3) return null;
  const total = BigInt(denominator);
  if (total === 0n) return null;
  const scale = 10n ** BigInt(fractionalDigits);
  const rounded = (BigInt(numerator) * 100n * scale * 2n + total) / (2n * total);
  const whole = rounded / scale;
  const fraction = fractionalDigits
    ? `.${(rounded % scale).toString().padStart(fractionalDigits, "0")}`
    : "";
  return `${whole}${fraction}%`;
}

export function isNegativePicoAmountString(value: string): boolean {
  return /^-?(0|[1-9]\d*)$/.test(value) && BigInt(value) < 0n;
}
