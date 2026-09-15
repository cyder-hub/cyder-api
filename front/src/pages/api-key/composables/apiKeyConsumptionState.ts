import {
  buildConsumptionPeriodRange,
  type ConsumptionPeriod,
  type ConsumptionRange,
} from "../../../composables/useConsumptionPeriod.ts";
import type {
  CreditConsumptionInterval,
  CreditConsumptionQueryRequest,
} from "../../../services/types/creditAccounts.ts";

export type ApiKeyConsumptionPeriod = ConsumptionPeriod | "custom";

export const API_KEY_CONSUMPTION_PERIODS: readonly ApiKeyConsumptionPeriod[] = [
  "today",
  "yesterday",
  "last7",
  "last30",
  "month",
  "previousMonth",
  "custom",
];

function parseDateInput(value: string): Date | null {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(value)) return null;
  const [year, month, day] = value.split("-").map(Number);
  const parsed = new Date(year, month - 1, day);
  if (
    parsed.getFullYear() !== year ||
    parsed.getMonth() !== month - 1 ||
    parsed.getDate() !== day
  ) {
    return null;
  }
  parsed.setHours(0, 0, 0, 0);
  return parsed;
}

export function buildCustomConsumptionRange(
  startInput: string,
  endInput: string,
): ConsumptionRange | null {
  const start = parseDateInput(startInput);
  const endDay = parseDateInput(endInput);
  if (!start || !endDay || endDay < start) return null;

  const end = new Date(endDay);
  end.setDate(end.getDate() + 1);
  return {
    start,
    end,
    interval: endDay.getTime() - start.getTime() <= 86_400_000 ? "hour" : "day",
  };
}

export function buildApiKeyConsumptionRange(
  period: ApiKeyConsumptionPeriod,
  customStart: string,
  customEnd: string,
  now = new Date(),
): ConsumptionRange | null {
  return period === "custom"
    ? buildCustomConsumptionRange(customStart, customEnd)
    : buildConsumptionPeriodRange(period, now);
}

export function buildApiKeyConsumptionRequest(
  apiKeyIds: number[],
  range: ConsumptionRange,
  timezone = Intl.DateTimeFormat().resolvedOptions().timeZone,
): CreditConsumptionQueryRequest {
  return {
    range: {
      start_time: range.start.getTime(),
      end_time: range.end.getTime(),
    },
    timezone,
    interval: range.interval.toUpperCase() as CreditConsumptionInterval,
    api_key_ids: [...new Set(apiKeyIds)].filter(
      (id) => Number.isSafeInteger(id) && id > 0,
    ),
  };
}

export function formatApiKeyConsumptionPicos(
  value: string | null | undefined,
  currency?: string | null,
): string | null {
  if (value == null || !/^\d+$/.test(value)) return null;
  const amount = BigInt(value);
  const whole = amount / 1_000_000_000_000n;
  const fraction = (amount % 1_000_000_000_000n)
    .toString()
    .padStart(12, "0")
    .replace(/0+$/, "");
  const decimal = `${whole}${fraction ? `.${fraction}` : ""}`;
  return currency ? `${currency} ${decimal}` : decimal;
}
