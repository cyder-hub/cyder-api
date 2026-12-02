import axios from "axios";
import { formatClock, type ScheduleDraft } from "./scheduleEditor.ts";
import type { PricingScheduleDetail, PricingScheduleVersion } from "@/services/types/pricingSchedules";

export function scheduleDraftFromVersion(detail: PricingScheduleDetail, version: PricingScheduleVersion): ScheduleDraft {
  return {
    name: detail.name,
    description: detail.description ?? "",
    timezone: version.payload.timezone,
    rules: version.payload.rules.map((rule) => ({
      rule_key: rule.rule_key, name: rule.name, day_kind: rule.day_kind,
      intervals: rule.intervals.map((interval) => ({ start: formatClock(interval.start_minute), end: formatClock(interval.end_minute) })),
    })),
    include_dates: version.payload.include_dates.map((entry) => ({ ...entry })),
    exclude_dates: [...version.payload.exclude_dates],
  };
}

export function scheduleVersionPhase(detail: PricingScheduleDetail, version: PricingScheduleVersion): "CURRENT" | "FUTURE" | "HISTORICAL" | "CANCELLED" {
  if (version.cancelled_at !== null) return "CANCELLED";
  if (version.id === detail.effective_version_id) return "CURRENT";
  if (version.id === detail.future_version_id) return "FUTURE";
  return "HISTORICAL";
}

export function isScheduleRevisionConflict(error: unknown): boolean {
  return axios.isAxiosError(error) && error.response?.data?.symbol === "PRICING_SCHEDULE_REVISION_CONFLICT";
}

export function scheduleFailureMessage(error: unknown, fallback: string): string {
  if (axios.isAxiosError(error)) {
    const message = error.response?.data?.msg;
    if (typeof message === "string" && message.trim()) return message;
  }
  return error instanceof Error && error.message ? error.message : fallback;
}

export function localDateTime(timestamp: number): string {
  const date = new Date(timestamp);
  return Number.isFinite(date.getTime()) ? new Date(timestamp - date.getTimezoneOffset() * 60_000).toISOString().slice(0, 16) : "";
}

export function parseLocalDateTime(value: string): number | null {
  const timestamp = Date.parse(value);
  return Number.isFinite(timestamp) && timestamp >= 0 ? timestamp : null;
}

export function defaultScheduleEffectiveFrom(now = Date.now()): string {
  // Leave time to fill the form, rounding up to the input's minute precision.
  return localDateTime(Math.ceil((now + 5 * 60_000) / 60_000) * 60_000);
}

export function parseFutureScheduleEffectiveFrom(value: string, now = Date.now()): number | null {
  const timestamp = parseLocalDateTime(value);
  return timestamp !== null && timestamp > now ? timestamp : null;
}

export function committedScheduleId(error: unknown): number | null {
  if (!axios.isAxiosError(error) || error.response?.status !== 503) return null;
  const data = error.response.data;
  if (data?.code !== 1202 || data?.symbol !== "RUNTIME_SYNC_FAILED" || data?.committed !== true
    || data.resource?.type !== "PRICING_SCHEDULE") return null;
  const id = data.resource.id;
  return Number.isSafeInteger(id) && id > 0 ? id : null;
}

export function sortScheduleVersions(versions: readonly PricingScheduleVersion[]): PricingScheduleVersion[] {
  return [...versions].sort((a,b)=>b.effective_from-a.effective_from || b.id-a.id);
}

export function scheduleEditingBase(detail: PricingScheduleDetail): PricingScheduleVersion | null {
  return detail.versions.find(v=>v.id===detail.effective_version_id)
    ?? detail.versions.find(v=>v.id===detail.future_version_id)
    ?? sortScheduleVersions(detail.versions)[0] ?? null;
}

export function scheduleVersionEffectiveFrom(detail: PricingScheduleDetail, id: number | null): number | null {
  return detail.versions.find(v=>v.id===id)?.effective_from ?? null;
}

export { normalizedScheduleName } from "./scheduleEditor.ts";
