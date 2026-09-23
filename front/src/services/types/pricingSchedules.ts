import type { SchedulePayload } from "@/pages/pricing-schedule/composables/scheduleEditor";

export interface PricingScheduleVersion {
  id: number;
  version_no: number;
  effective_from: number;
  created_at: number;
  cancelled_at: number | null;
  cancellation_reason: string | null;
  schema_version: 1;
  payload_sha256: string;
  payload: SchedulePayload;
}

export interface PricingScheduleRateCardReference {
  rate_card_id: number;
  rate_card_name: string;
  rate_card_archived_at: number | null;
  version_id: number;
  version_no: number;
  effective_from: number;
  cancelled_at: number | null;
  phase: "CURRENT" | "FUTURE" | "HISTORICAL";
}

export interface PricingScheduleDetail {
  id: number;
  name_key: string;
  name: string;
  description: string | null;
  revision: number;
  current_version_id: number | null;
  effective_version_id: number | null;
  future_version_id: number | null;
  archived_at: number | null;
  created_at: number;
  updated_at: number;
  versions: PricingScheduleVersion[];
  referencing_rate_cards: PricingScheduleRateCardReference[];
  current_reference_count: number;
  future_reference_count: number;
}

export interface PricingScheduleListPage {
  page: number;
  page_size: number;
  total: number;
  items: PricingScheduleDetail[];
}

export interface PricingSchedulePreview {
  schedule_id: number | null;
  version_id: number | null;
  pricing_at: number;
  timezone: string;
  local_date: string;
  local_datetime: string;
  matched: boolean;
  reason: "EXCLUDED_DATE" | "INCLUDED_DATE" | "BASE_RULE" | "NO_MATCH";
  rule_keys: string[];
}

export interface CreatePricingSchedulePayload {
  name_key: string;
  name: string;
  description: string | null;
  effective_from: number;
  payload: SchedulePayload;
}

export interface PublishPricingSchedulePayload {
  expected_revision: number;
  effective_from: number;
  payload: SchedulePayload;
}

export interface UpdatePricingSchedulePayload {
  expected_revision: number;
  name_key: string;
  name: string;
  description: string | null;
  archive: boolean;
}
