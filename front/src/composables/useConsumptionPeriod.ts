import { computed, ref, type ComputedRef, type Ref } from "vue";

export type ConsumptionPeriod =
  | "today"
  | "yesterday"
  | "last7"
  | "last30"
  | "month"
  | "previousMonth";

export type ConsumptionInterval = "hour" | "day";

export interface ConsumptionRange {
  start: Date;
  end: Date;
  interval: ConsumptionInterval;
}

export interface ConsumptionLoadGate {
  begin(): number;
  isCurrent(generation: number): boolean;
}

export function createConsumptionLoadGate(): ConsumptionLoadGate {
  let currentGeneration = 0;
  return {
    begin: () => ++currentGeneration,
    isCurrent: (generation) => generation === currentGeneration,
  };
}

function startOfLocalDay(value: Date): Date {
  const result = new Date(value);
  result.setHours(0, 0, 0, 0);
  return result;
}

export function buildConsumptionPeriodRange(
  period: ConsumptionPeriod,
  now = new Date(),
): ConsumptionRange {
  const current = new Date(now);
  if (period === "today") {
    return { start: startOfLocalDay(current), end: current, interval: "hour" };
  }
  if (period === "yesterday") {
    const end = startOfLocalDay(current);
    const start = new Date(end);
    start.setDate(start.getDate() - 1);
    return { start, end, interval: "hour" };
  }
  if (period === "month") {
    return {
      start: new Date(current.getFullYear(), current.getMonth(), 1),
      end: current,
      interval: "day",
    };
  }
  if (period === "previousMonth") {
    return {
      start: new Date(current.getFullYear(), current.getMonth() - 1, 1),
      end: new Date(current.getFullYear(), current.getMonth(), 1),
      interval: "day",
    };
  }

  const start = startOfLocalDay(current);
  start.setDate(start.getDate() - (period === "last7" ? 6 : 29));
  return { start, end: current, interval: "day" };
}

export function consumptionPeriodScope(
  range: ConsumptionRange,
  timezone: string,
  filters: { provider_id?: number; api_key_id?: number } = {},
) {
  return {
    range: {
      start_time: range.start.getTime(),
      end_time: range.end.getTime(),
    },
    timezone,
    filters,
  };
}

export function useConsumptionPeriod(
  initial: ConsumptionPeriod = "today",
): {
  period: Ref<ConsumptionPeriod>;
  range: ComputedRef<ConsumptionRange>;
} {
  const period = ref<ConsumptionPeriod>(initial);
  const range = computed(() => buildConsumptionPeriodRange(period.value));
  return { period, range };
}
