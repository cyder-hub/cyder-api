<script setup lang="ts">
import { computed } from "vue";
import { AlertTriangle, ArrowRight, CircleHelp, Loader2 } from "lucide-vue-next";

import SectionHeader from "@/components/SectionHeader.vue";
import StatsStrip, { type StatsStripItem } from "@/components/StatsStrip.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useAppI18n } from "@/i18n";
import type {
  CostAnalysisQueryResponse,
  CostAnalysisTopDimension,
  CostAnalysisTopRow,
} from "@/services/types";
import { formatNumberValue } from "@/utils/number";
import {
  COST_ANALYSIS_USAGE_DETAILS,
  COST_ANALYSIS_USAGE_METERS,
  formatCostMicros,
  type CostExplorerViewModel,
} from "../composables/costViewModel";
import { costGapLabel, costUsageLabel } from "../composables/costLabels";
import { costTopRowKey } from "../composables/costLogicalIdentity";

const props = defineProps<{
  query: CostAnalysisQueryResponse | null;
  viewModel: CostExplorerViewModel | null;
  loading: boolean;
  error: string | null;
}>();

const emit = defineEmits<{
  retry: [];
  currency: [currencyCode: string];
}>();

const { t } = useAppI18n();

const requestCoverage = computed<StatsStripItem[]>(() => {
  const value = props.query?.request_coverage;
  if (!value) return [];
  return [
    { key: "total", label: t("costPage.coverage.total"), value: formatNumberValue(value.total_request_count) },
    { key: "billable", label: t("costPage.coverage.billable"), value: formatNumberValue(value.dispatched_billable_request_count) },
    { key: "nonBillable", label: t("costPage.coverage.nonBillable"), value: formatNumberValue(value.non_billable_request_count), tone: "muted" },
    { key: "notDispatched", label: t("costPage.coverage.notDispatched"), value: formatNumberValue(value.not_dispatched_request_count), tone: "muted" },
    { key: "assigned", label: t("costPage.coverage.assignedCurrency"), value: formatNumberValue(value.assigned_currency_request_count) },
    { key: "unassigned", label: t("costPage.coverage.unassignedCurrency"), value: formatNumberValue(value.unassigned_currency_request_count), tone: value.unassigned_currency_request_count > 0 ? "warning" : "default" },
  ];
});

const ratingCoverage = computed<StatsStripItem[]>(() => {
  const value = props.query?.rating_coverage;
  if (!value) return [];
  return [
    { key: "rated", label: t("costPage.ratingStatus.rated"), value: formatNumberValue(value.rated_request_count), tone: "success" },
    { key: "partial", label: t("costPage.ratingStatus.partiallyRated"), value: formatNumberValue(value.partially_rated_request_count), tone: value.partially_rated_request_count > 0 ? "warning" : "default" },
    { key: "unrated", label: t("costPage.ratingStatus.unrated"), value: formatNumberValue(value.unrated_request_count), tone: value.unrated_request_count > 0 ? "warning" : "default" },
    { key: "failed", label: t("costPage.ratingStatus.ratingFailed"), value: formatNumberValue(value.rating_failed_request_count), tone: value.rating_failed_request_count > 0 ? "danger" : "default" },
    { key: "missing", label: t("costPage.coverage.ratingEvidenceMissing"), value: formatNumberValue(value.rating_evidence_missing_request_count), tone: value.rating_evidence_missing_request_count > 0 ? "danger" : "default" },
  ];
});

const reportedCoverage = computed<StatsStripItem[]>(() => {
  const value = props.query?.reported_coverage;
  if (!value) return [];
  return [
    { key: "configured", label: t("costPage.reported.configured"), value: formatNumberValue(value.configured_request_count) },
    { key: "valid", label: t("costPage.reported.valid"), value: formatNumberValue(value.valid_reported_request_count), tone: "success" },
    { key: "missing", label: t("costPage.reported.missing"), value: formatNumberValue(value.missing_reported_request_count), tone: value.missing_reported_request_count > 0 ? "warning" : "default" },
    { key: "invalid", label: t("costPage.reported.invalid"), value: formatNumberValue(value.invalid_reported_request_count), tone: value.invalid_reported_request_count > 0 ? "danger" : "default" },
    { key: "comparable", label: t("costPage.reported.comparable"), value: formatNumberValue(value.comparable_request_count) },
  ];
});

const moneyItems = computed<StatsStripItem[]>(() => {
  const money = props.query?.money;
  if (!money) return [];
  return [
    {
      key: "complete",
      label: t("costPage.money.complete"),
      value: formatCostMicros(money.complete_cost_micros, money.currency_code) ?? t("common.notAvailable"),
      mono: true,
    },
    {
      key: "known",
      label: t("costPage.money.known"),
      value: formatCostMicros(money.known_cost_micros, money.currency_code) ?? t("common.notAvailable"),
      secondary: props.viewModel?.known_cost_state === "LOWER_BOUND" ? t("costPage.money.lowerBound") : null,
      tone: props.viewModel?.known_cost_state === "LOWER_BOUND" ? "warning" : "default",
      mono: true,
    },
    {
      key: "average",
      label: t("costPage.money.averageRated"),
      value: formatCostMicros(money.average_rated_cost_micros, money.currency_code) ?? t("common.notAvailable"),
      mono: true,
    },
    {
      key: "knownPerBillable",
      label: t("costPage.money.knownPerBillable"),
      value: formatCostMicros(money.known_cost_per_billable_request_micros, money.currency_code) ?? t("common.notAvailable"),
      secondary: t("costPage.money.lowerBound"),
      mono: true,
    },
  ];
});

const topDimensions: CostAnalysisTopDimension[] = [
  "PROVIDER",
  "MODEL",
  "API_KEY",
  "SOURCE",
  "LOGICAL_MODEL",
];

function topRows(dimension: CostAnalysisTopDimension) {
  return props.query?.top.filter((item) => item.dimension === dimension) ?? [];
}

function usageValue(
  key: string,
  detail: boolean,
) {
  return detail
    ? props.query?.usage_details.find((item) => item.detail === key)?.value ?? null
    : props.query?.usage_meters.find((item) => item.meter === key)?.value ?? null;
}

function usageKnownSum(key: string, detail: boolean): string {
  const value = usageValue(key, detail)?.known_sum;
  return value === null || value === undefined
    ? t("common.notAvailable")
    : formatNumberValue(value);
}

function usageCoverage(key: string, detail: boolean): string {
  const value = usageValue(key, detail);
  return value
    ? t("costPage.usage.coverage", {
        known: formatNumberValue(value.known_value_count),
        applicable: formatNumberValue(value.applicable_value_count),
      })
    : t("common.notAvailable");
}

function topTitle(dimension: CostAnalysisTopDimension): string {
  if (dimension === "PROVIDER") return t("costPage.top.provider");
  if (dimension === "MODEL") return t("costPage.top.model");
  if (dimension === "API_KEY") return t("costPage.top.apiKey");
  if (dimension === "SOURCE") return t("costPage.top.source");
  return t("costPage.top.logicalModel");
}

function topLabel(row: CostAnalysisTopRow): string {
  if (row.dimension !== "LOGICAL_MODEL") return row.snapshot_label;
  if (row.bucket.kind === "LOGICAL_MODEL") return row.bucket.snapshot_label;
  if (row.bucket.kind === "DIRECT") return t("costPage.logicalBucket.direct");
  if (row.bucket.kind === "UNRESOLVED_LOGICAL") {
    return t("costPage.logicalBucket.unresolved");
  }
  return t("costPage.logicalBucket.unknown");
}

function topMeta(row: CostAnalysisTopRow): string {
  if (row.dimension !== "LOGICAL_MODEL") return `#${row.id}`;
  return row.bucket.kind === "LOGICAL_MODEL"
    ? `#${row.bucket.logical_model_id}`
    : row.bucket.kind;
}

function topDeleted(row: CostAnalysisTopRow): boolean {
  return (
    row.dimension === "LOGICAL_MODEL" &&
    row.bucket.kind === "LOGICAL_MODEL" &&
    !row.bucket.exists
  );
}

function contributionLabel(value: string): string {
  if (value === "COMPLETE_RATED") return t("costPage.money.completeRatedContribution");
  if (value === "PARTIALLY_RATED_KNOWN") return t("costPage.money.partialKnownContribution");
  return t("costPage.money.failedKnownContribution");
}

function contributionClass(value: string): string {
  if (value === "COMPLETE_RATED") return "border-emerald-200 bg-emerald-50/60";
  if (value === "PARTIALLY_RATED_KNOWN") return "border-amber-200 bg-amber-50/60";
  return "border-red-200 bg-red-50/60";
}
</script>

<template>
  <div v-if="loading" class="flex items-center justify-center rounded-xl border border-dashed border-gray-200 bg-white py-16 text-sm text-gray-500">
    <Loader2 class="mr-2 h-4 w-4 animate-spin" />
    {{ t("costPage.analysis.loading") }}
  </div>
  <div v-else-if="error" class="rounded-xl border border-red-200 bg-red-50 p-5">
    <p class="text-sm text-red-800" role="alert">{{ error }}</p>
    <Button variant="outline" class="mt-3" @click="emit('retry')">{{ t("common.retry") }}</Button>
  </div>
  <div v-else-if="query && viewModel" class="space-y-4">
    <div v-if="viewModel.empty" class="rounded-xl border border-dashed border-gray-200 bg-white px-5 py-12 text-center">
      <CircleHelp class="mx-auto h-7 w-7 text-gray-300" />
      <h2 class="mt-3 text-sm font-semibold text-gray-900">{{ t("costPage.analysis.empty") }}</h2>
      <p class="mt-1 text-sm text-gray-500">{{ t("costPage.analysis.emptyDescription") }}</p>
    </div>

    <template v-else>
      <section class="space-y-3">
        <SectionHeader :title="t('costPage.coverage.title')" />
        <StatsStrip :items="requestCoverage" grid-class="grid-cols-2 md:grid-cols-3 xl:grid-cols-6" />
        <StatsStrip :items="ratingCoverage" grid-class="grid-cols-2 md:grid-cols-3 xl:grid-cols-5" />
      </section>

      <section v-if="!query.money" class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
        <SectionHeader :title="t('costPage.currency.title')" />
        <div v-if="viewModel.currency_state === 'ONLY_UNKNOWN'" class="mt-3 flex gap-3 rounded-lg border border-amber-200 bg-amber-50 p-4 text-sm text-amber-800">
          <AlertTriangle class="mt-0.5 h-4 w-4 shrink-0" />
          <p>{{ t("costPage.currency.onlyUnknown") }}</p>
        </div>
        <div v-else class="mt-3 grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-3">
          <button
            v-for="partition in query.by_currency"
            :key="partition.currency_code"
            type="button"
            class="group rounded-lg border border-gray-200 p-4 text-left transition-colors hover:border-gray-400 hover:bg-gray-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-gray-400"
            @click="emit('currency', partition.currency_code)"
          >
            <div class="flex items-center justify-between gap-3">
              <span class="font-semibold text-gray-900">{{ partition.currency_code }}</span>
              <ArrowRight class="h-4 w-4 text-gray-400 group-hover:text-gray-700" />
            </div>
            <p class="mt-2 font-mono text-lg text-gray-900">
              {{ formatCostMicros(partition.known_cost_micros, partition.currency_code) }}
            </p>
            <p class="mt-1 text-xs text-gray-500">
              {{ t("costPage.currency.requestsRated", { requests: formatNumberValue(partition.request_count), rated: formatNumberValue(partition.rated_request_count) }) }}
            </p>
          </button>
        </div>
      </section>

      <section v-else class="space-y-3">
        <div class="flex flex-wrap items-center gap-2">
          <SectionHeader :title="t('costPage.money.title', { currency: query.money.currency_code })" />
          <Badge v-if="viewModel.known_cost_state === 'LOWER_BOUND'" class="border-amber-200 bg-amber-50 text-amber-700">
            {{ t("costPage.money.lowerBound") }}
          </Badge>
        </div>
        <StatsStrip :items="moneyItems" grid-class="grid-cols-1 sm:grid-cols-2 xl:grid-cols-4" />
        <div class="grid grid-cols-1 gap-2 sm:grid-cols-3">
          <div v-for="contribution in query.money.contributions" :key="contribution.kind" class="rounded-lg border px-4 py-3" :class="contributionClass(contribution.kind)">
            <p class="text-xs text-gray-500">{{ contributionLabel(contribution.kind) }}</p>
            <p class="mt-1 font-mono text-sm text-gray-900">{{ formatCostMicros(contribution.amount_micros, query.money.currency_code) }}</p>
            <p class="mt-1 text-xs text-gray-500">{{ formatNumberValue(contribution.request_count) }} {{ t("costPage.common.requests") }}</p>
          </div>
        </div>
      </section>

      <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
        <SectionHeader :title="t('costPage.usage.title')" />
        <div class="mt-3 grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-5">
          <div v-for="meter in COST_ANALYSIS_USAGE_METERS" :key="meter" class="rounded-lg bg-gray-50 p-3">
            <p class="text-xs text-gray-500">{{ costUsageLabel(meter, t) }}</p>
            <p class="mt-1 font-mono text-sm text-gray-900">{{ usageKnownSum(meter, false) }}</p>
            <p class="mt-1 text-[11px] text-gray-500">{{ usageCoverage(meter, false) }}</p>
          </div>
          <div v-for="detail in COST_ANALYSIS_USAGE_DETAILS" :key="detail" class="rounded-lg border border-dashed border-gray-200 p-3">
            <p class="text-xs text-gray-500">{{ costUsageLabel(detail, t) }}</p>
            <p class="mt-1 font-mono text-sm text-gray-900">{{ usageKnownSum(detail, true) }}</p>
            <p class="mt-1 text-[11px] text-gray-500">{{ usageCoverage(detail, true) }}</p>
          </div>
        </div>
      </section>

      <section v-if="query.money" class="grid grid-cols-1 gap-4 xl:grid-cols-2">
        <div v-for="dimension in topDimensions" :key="dimension" class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
          <SectionHeader :title="topTitle(dimension)" />
          <div v-if="topRows(dimension).length" class="mt-3 space-y-2">
            <div v-for="row in topRows(dimension)" :key="costTopRowKey(row)" class="flex items-center justify-between gap-3 rounded-lg bg-gray-50 px-3 py-2.5">
              <div class="min-w-0">
                <div class="flex min-w-0 flex-wrap items-center gap-1.5">
                  <p class="truncate text-sm font-medium text-gray-900">{{ topLabel(row) }}</p>
                  <Badge v-if="topDeleted(row)" variant="outline" class="border-amber-200 bg-amber-50 text-amber-700">{{ t("costPage.logicalBucket.deleted") }}</Badge>
                </div>
                <p class="mt-0.5 font-mono text-[11px] text-gray-500">{{ topMeta(row) }} · {{ formatNumberValue(row.request_count) }} {{ t("costPage.common.requests") }}</p>
              </div>
              <p class="shrink-0 font-mono text-xs text-gray-900">{{ formatCostMicros(row.known_cost_micros, query.money.currency_code) }}</p>
            </div>
          </div>
          <p v-else class="mt-3 text-sm text-gray-500">{{ t("costPage.top.empty") }}</p>
        </div>
      </section>

      <section class="grid grid-cols-1 gap-4 xl:grid-cols-2">
        <div class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
          <SectionHeader :title="t('costPage.gaps.title')" />
          <div v-if="query.gaps.length" class="mt-3 space-y-2">
            <div v-for="gap in query.gaps" :key="`${gap.code}-${gap.meter ?? 'none'}`" class="flex items-center justify-between gap-3 rounded-lg bg-gray-50 px-3 py-2.5">
              <div class="min-w-0">
                <p class="break-words text-xs font-medium text-gray-800">{{ costGapLabel(gap.code, t) }}</p>
                <p v-if="gap.meter" class="mt-0.5 text-[11px] text-gray-500">{{ costUsageLabel(gap.meter, t) }}</p>
              </div>
              <Badge :class="gap.request_count > 0 ? 'border-amber-200 bg-amber-50 text-amber-700' : ''">{{ formatNumberValue(gap.request_count) }}</Badge>
            </div>
          </div>
          <p v-else class="mt-3 text-sm text-gray-500">{{ t("costPage.gaps.empty") }}</p>
        </div>

        <div class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
          <div class="flex flex-wrap items-center gap-2">
            <SectionHeader :title="t('costPage.reported.title')" />
            <Badge v-if="viewModel.reported_state === 'MISMATCH'" class="border-amber-200 bg-amber-50 text-amber-700">{{ t("costPage.reported.mismatch") }}</Badge>
          </div>
          <StatsStrip :items="reportedCoverage" grid-class="grid-cols-2 sm:grid-cols-3" class="mt-3" />
          <dl v-if="query.reported_comparison && query.money" class="mt-3 grid grid-cols-2 gap-2 rounded-lg bg-gray-50 p-3 text-sm">
            <div><dt class="text-xs text-gray-500">{{ t("costPage.reported.local") }}</dt><dd class="mt-1 font-mono text-xs">{{ formatCostMicros(query.reported_comparison.local_cost_micros, query.money.currency_code) }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.reported.upstream") }}</dt><dd class="mt-1 font-mono text-xs">{{ formatCostMicros(query.reported_comparison.reported_cost_micros, query.money.currency_code) }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.reported.difference") }}</dt><dd class="mt-1 font-mono text-xs">{{ formatCostMicros(query.reported_comparison.difference_micros, query.money.currency_code) }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.reported.relative") }}</dt><dd class="mt-1 font-mono text-xs">{{ query.reported_comparison.relative_difference_ppm === null ? t("common.notAvailable") : `${formatNumberValue(query.reported_comparison.relative_difference_ppm)} ppm` }}</dd></div>
          </dl>
        </div>
      </section>
    </template>
  </div>
</template>
