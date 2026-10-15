import { getDayOfWeek, parseDate } from "@internationalized/date";

export type DayKind = "EVERY_DAY" | "MONDAY_TO_FRIDAY" | "SATURDAY_AND_SUNDAY";
export interface EditableInterval { start: string; end: string }
export interface EditableRule {
  rule_key: string;
  name: string;
  day_kind: DayKind;
  intervals: EditableInterval[];
}
export interface IncludedDate { date: string; rule_key: string }
export interface ScheduleDraft {
  name: string;
  description: string;
  timezone: string;
  rules: EditableRule[];
  include_dates: IncludedDate[];
  exclude_dates: string[];
}
export interface SchedulePayload {
  timezone: string;
  rules: { rule_key: string; name: string; day_kind: DayKind; intervals: { start_minute: number; end_minute: number }[] }[];
  include_dates: IncludedDate[];
  exclude_dates: string[];
}
export type ScheduleIssueCode =
  | "name" | "description" | "timezone" | "rules" | "ruleKey" | "ruleName"
  | "duplicateRuleKey" | "intervals" | "interval" | "overlap" | "tooMany"
  | "date" | "duplicateDate" | "conflictingDate" | "missingRule";
export interface ScheduleIssue { path: string; code: ScheduleIssueCode }

export function createScheduleDraft(): ScheduleDraft {
  return {
    name: "", description: "", timezone: "UTC",
    rules: [{ rule_key: "rule_1", name: "", day_kind: "EVERY_DAY", intervals: [{ start: "09:00", end: "17:00" }] }],
    include_dates: [], exclude_dates: [],
  };
}

export function nextRuleKey(rules: EditableRule[]): string {
  let index = 1;
  while (rules.some((rule) => rule.rule_key === `rule_${index}`)) index++;
  return `rule_${index}`;
}

export function parseClock(value: string, end = false): number | null {
  if (!/^\d{2}:\d{2}$/.test(value)) return null;
  const hour = Number(value.slice(0, 2));
  const minute = Number(value.slice(3));
  if (minute > 59 || hour > 24 || (hour === 24 && (minute !== 0 || !end))) return null;
  return hour * 60 + minute;
}

export function formatClock(minute: number): string {
  return `${String(Math.floor(minute / 60)).padStart(2, "0")}:${String(minute % 60).padStart(2, "0")}`;
}

export function validCalendarDate(value: string): boolean {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(value)) return false;
  try { return parseDate(value).toString() === value; } catch { return false; }
}

export function formatDateLabel(date: string, locale: string): string {
  if (!validCalendarDate(date)) return date;
  const weekday = getDayOfWeek(parseDate(date), locale, "sun");
  const names = locale.startsWith("zh")
    ? ["日", "一", "二", "三", "四", "五", "六"]
    : ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
  return locale.startsWith("zh")
    ? `${date} 星期${names[weekday]}`
    : `${date} ${names[weekday]}`;
}

export function toggleExcludedDate(draft: ScheduleDraft, date: string): void {
  const index = draft.exclude_dates.indexOf(date);
  if (index >= 0) draft.exclude_dates.splice(index, 1);
  else draft.exclude_dates.push(date);
  draft.exclude_dates.sort();
}

export function toggleIncludedDate(draft: ScheduleDraft, date: string, ruleKey: string): "added" | "removed" | "conflict" {
  const index = draft.include_dates.findIndex((entry) => entry.date === date);
  if (index >= 0) {
    if (draft.include_dates[index]!.rule_key !== ruleKey) return "conflict";
    draft.include_dates.splice(index, 1);
    return "removed";
  }
  draft.include_dates.push({ date, rule_key: ruleKey });
  draft.include_dates.sort((a, b) => a.date.localeCompare(b.date));
  return "added";
}

export function normalizedScheduleName(value: string): string | null {
  // Match Rust str::trim (Unicode White_Space), including NEL and preserving BOM.
  const name=value.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, "");
  return !name || new TextEncoder().encode(name).length>120 || /[\u0000-\u001f\u007f-\u009f]/u.test(name) ? null : name;
}

export function validateScheduleDraft(draft: ScheduleDraft): ScheduleIssue[] {
  const issues: ScheduleIssue[] = [];
  const add = (path: string, code: ScheduleIssueCode) => issues.push({ path, code });
  if (normalizedScheduleName(draft.name) === null) add("name", "name");
  if (new TextEncoder().encode(draft.description).length > 1000 || /[\x00-\x1f\x7f]/.test(draft.description)) add("description", "description");
  try { new Intl.DateTimeFormat("en", { timeZone: draft.timezone }).format(0); }
  catch { add("timezone", "timezone"); }
  if (!draft.rules.length) add("rules", "rules");
  if (draft.rules.length > 64) add("rules", "tooMany");
  const keys = new Set<string>();
  let intervalCount = 0;
  draft.rules.forEach((rule, ruleIndex) => {
    const prefix = `rules.${ruleIndex}`;
    if (!/^[a-z0-9_-]{1,64}$/.test(rule.rule_key)) add(`${prefix}.rule_key`, "ruleKey");
    if (keys.has(rule.rule_key)) add(`${prefix}.rule_key`, "duplicateRuleKey");
    keys.add(rule.rule_key);
    if (!rule.name || rule.name !== rule.name.trim() || new TextEncoder().encode(rule.name).length > 120 || /[\x00-\x1f\x7f]/.test(rule.name)) add(`${prefix}.name`, "ruleName");
    if (!["EVERY_DAY", "MONDAY_TO_FRIDAY", "SATURDAY_AND_SUNDAY"].includes(rule.day_kind)) add(`${prefix}.day_kind`, "rules");
    if (!rule.intervals.length) add(`${prefix}.intervals`, "intervals");
    intervalCount += rule.intervals.length;
    const windows: { start: number; end: number; index: number }[] = [];
    rule.intervals.forEach((interval, index) => {
      const start = parseClock(interval.start);
      const end = parseClock(interval.end, true);
      if (start === null || end === null || start >= end) add(`${prefix}.intervals.${index}`, "interval");
      else windows.push({ start, end, index });
    });
    windows.sort((a, b) => a.start - b.start || a.end - b.end);
    for (let index = 1; index < windows.length; index++) {
      if (windows[index - 1]!.end > windows[index]!.start) add(`${prefix}.intervals.${windows[index]!.index}`, "overlap");
    }
  });
  if (intervalCount > 64) add("rules", "tooMany");
  const included = new Map<string, string>();
  draft.include_dates.forEach((entry, index) => {
    if (!validCalendarDate(entry.date)) add(`include_dates.${index}`, "date");
    if (!keys.has(entry.rule_key)) add(`include_dates.${index}`, "missingRule");
    if (included.has(entry.date)) add(`include_dates.${index}`, included.get(entry.date) === entry.rule_key ? "duplicateDate" : "conflictingDate");
    included.set(entry.date, entry.rule_key);
  });
  const excluded = new Set<string>();
  draft.exclude_dates.forEach((date, index) => {
    if (!validCalendarDate(date)) add(`exclude_dates.${index}`, "date");
    if (excluded.has(date)) add(`exclude_dates.${index}`, "duplicateDate");
    excluded.add(date);
  });
  if (draft.include_dates.length + draft.exclude_dates.length > 4096) add("dates", "tooMany");
  return issues;
}

export function toSchedulePayload(draft: ScheduleDraft): SchedulePayload | null {
  if (validateScheduleDraft(draft).length) return null;
  return {
    timezone: draft.timezone,
    rules: draft.rules.map((rule) => ({
      rule_key: rule.rule_key, name: rule.name, day_kind: rule.day_kind,
      intervals: rule.intervals.map((interval) => ({ start_minute: parseClock(interval.start)!, end_minute: parseClock(interval.end, true)! }))
        .sort((a, b) => a.start_minute - b.start_minute || a.end_minute - b.end_minute),
    })),
    include_dates: [...draft.include_dates].sort((a, b) => a.date.localeCompare(b.date)),
    exclude_dates: [...draft.exclude_dates].sort(),
  };
}
