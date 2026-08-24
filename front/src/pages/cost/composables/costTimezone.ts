interface LocalDateTimeParts {
  year: number;
  month: number;
  day: number;
  hour: number;
  minute: number;
  second: number;
  millisecond: number;
}

const formatterCache = new Map<string, Intl.DateTimeFormat>();

function formatter(timezone: string): Intl.DateTimeFormat {
  const cached = formatterCache.get(timezone);
  if (cached) return cached;
  const created = new Intl.DateTimeFormat("en-CA", {
    timeZone: timezone,
    calendar: "iso8601",
    numberingSystem: "latn",
    hourCycle: "h23",
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    fractionalSecondDigits: 3,
  });
  formatterCache.set(timezone, created);
  return created;
}

function zonedParts(timestamp: number, timezone: string): LocalDateTimeParts | null {
  if (!Number.isSafeInteger(timestamp)) return null;
  try {
    const values = new Map(
      formatter(timezone)
        .formatToParts(new Date(timestamp))
        .filter((part) => part.type !== "literal")
        .map((part) => [part.type, Number(part.value)]),
    );
    const parts = {
      year: values.get("year"),
      month: values.get("month"),
      day: values.get("day"),
      hour: values.get("hour"),
      minute: values.get("minute"),
      second: values.get("second"),
      millisecond: values.get("fractionalSecond"),
    };
    return Object.values(parts).every(Number.isInteger)
      ? (parts as LocalDateTimeParts)
      : null;
  } catch {
    return null;
  }
}

function pad(value: number, width = 2): string {
  return String(value).padStart(width, "0");
}

function sameParts(left: LocalDateTimeParts, right: LocalDateTimeParts): boolean {
  return (
    left.year === right.year &&
    left.month === right.month &&
    left.day === right.day &&
    left.hour === right.hour &&
    left.minute === right.minute &&
    left.second === right.second &&
    left.millisecond === right.millisecond
  );
}

export function formatCostDatetimeInput(
  timestamp: number,
  timezone: string,
): string {
  const parts = zonedParts(timestamp, timezone);
  if (!parts) return "";
  return `${pad(parts.year, 4)}-${pad(parts.month)}-${pad(parts.day)}T${pad(parts.hour)}:${pad(parts.minute)}:${pad(parts.second)}.${pad(parts.millisecond, 3)}`;
}

export function parseCostDatetimeInput(
  value: string,
  timezone: string,
): number | null {
  const match = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,3}))?)?$/.exec(
    value,
  );
  if (!match) return null;
  const expected: LocalDateTimeParts = {
    year: Number(match[1]),
    month: Number(match[2]),
    day: Number(match[3]),
    hour: Number(match[4]),
    minute: Number(match[5]),
    second: Number(match[6] ?? 0),
    millisecond: Number((match[7] ?? "").padEnd(3, "0") || 0),
  };
  const wallClock = Date.UTC(
    expected.year,
    expected.month - 1,
    expected.day,
    expected.hour,
    expected.minute,
    expected.second,
    expected.millisecond,
  );
  const normalized = new Date(wallClock);
  if (
    expected.year < 1970 ||
    normalized.getUTCFullYear() !== expected.year ||
    normalized.getUTCMonth() + 1 !== expected.month ||
    normalized.getUTCDate() !== expected.day ||
    normalized.getUTCHours() !== expected.hour ||
    normalized.getUTCMinutes() !== expected.minute ||
    normalized.getUTCSeconds() !== expected.second ||
    normalized.getUTCMilliseconds() !== expected.millisecond
  ) {
    return null;
  }

  const offsets = new Set<number>();
  for (const probe of [wallClock - 172_800_000, wallClock, wallClock + 172_800_000]) {
    const parts = zonedParts(probe, timezone);
    if (!parts) return null;
    offsets.add(
      Date.UTC(
        parts.year,
        parts.month - 1,
        parts.day,
        parts.hour,
        parts.minute,
        parts.second,
        parts.millisecond,
      ) - probe,
    );
  }
  const candidates = [...offsets]
    .map((offset) => wallClock - offset)
    .filter((candidate) => {
      const parts = zonedParts(candidate, timezone);
      return parts !== null && sameParts(parts, expected);
    });
  return candidates.length ? Math.min(...candidates) : null;
}
