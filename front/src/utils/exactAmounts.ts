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
  const decimal = `${sign}${whole}${fraction ? `.${fraction}` : ".00"}`;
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
