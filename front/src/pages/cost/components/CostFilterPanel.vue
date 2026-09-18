<script setup lang="ts">
import { computed, reactive, ref, watch } from "vue";
import { Filter, FilterX } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@/components/ui/collapsible";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { useAppI18n } from "@/i18n";
import type {
  CostAnalysisFacetsResponse,
  CostAnalysisFilter,
  CostAnalysisInterval,
  CostAnalysisTopN,
} from "@/services/types";
import type {
  CostRoutePatch,
  CostRouteState,
} from "../composables/useCostRouteState";
import {
  COST_ANALYSIS_DEFAULT_RANGE_MS,
  resolveBrowserCostTimezone,
} from "../composables/useCostRouteState";
import {
  formatCostDatetimeInput,
  parseCostDatetimeInput,
} from "../composables/costTimezone";
import CostFilterSelect from "./CostFilterSelect.vue";

const props = defineProps<{
  state: CostRouteState;
  facets: CostAnalysisFacetsResponse | null;
  loading: boolean;
  disabled?: boolean;
}>();

const emit = defineEmits<{
  apply: [patch: CostRoutePatch];
}>();

const { t } = useAppI18n();
const validationError = ref("");
const advancedOpen = ref(false);

interface FilterDraft {
  start: string;
  end: string;
  timezone: string;
  interval: string;
  topN: string;
  apiKeyId: string;
  providerId: string;
  modelId: string;
  channelType: string;
  apiId: string;
  logicalModelId: string;
  requestedNamespace: string;
  requestedVariant: string;
  downstreamProtocol: string;
  upstreamProtocol: string;
  modelKind: string;
  requestStatus: string;
  usageCompleteness: string;
  usageFinality: string;
  ratingStatus: string;
  currency: string;
}

const draft = reactive<FilterDraft>({
  start: "",
  end: "",
  timezone: "",
  interval: "AUTO",
  topN: "5",
  apiKeyId: "ALL",
  providerId: "ALL",
  modelId: "ALL",
  channelType: "ALL",
  apiId: "ALL",
  logicalModelId: "ALL",
  requestedNamespace: "ALL",
  requestedVariant: "ALL",
  downstreamProtocol: "ALL",
  upstreamProtocol: "ALL",
  modelKind: "ALL",
  requestStatus: "ALL",
  usageCompleteness: "ALL",
  usageFinality: "ALL",
  ratingStatus: "ALL",
  currency: "ALL",
});

function hydrate(state: CostRouteState): void {
  const timezone = state.timezone ?? resolveBrowserCostTimezone() ?? "UTC";
  draft.start = formatCostDatetimeInput(state.range.start_time, timezone);
  draft.end = formatCostDatetimeInput(state.range.end_time, timezone);
  draft.timezone = state.timezone ?? "";
  draft.interval = state.interval;
  draft.topN = String(state.top_n);
  draft.apiKeyId = state.filters.api_key_id ? String(state.filters.api_key_id) : "ALL";
  draft.providerId = state.filters.provider_id ? String(state.filters.provider_id) : "ALL";
  draft.modelId = state.filters.model_id ? String(state.filters.model_id) : "ALL";
  draft.channelType = state.filters.channel_type ?? "ALL";
  draft.apiId = state.filters.api_id ?? "ALL";
  draft.logicalModelId = state.filters.logical_model_id
    ? String(state.filters.logical_model_id)
    : "ALL";
  draft.requestedNamespace = state.filters.requested_model_namespace ?? "ALL";
  draft.requestedVariant = state.filters.requested_model_variant ?? "ALL";
  draft.downstreamProtocol = state.filters.downstream_protocol ?? "ALL";
  draft.upstreamProtocol = state.filters.upstream_protocol ?? "ALL";
  draft.modelKind = state.filters.model_kind ?? "ALL";
  draft.requestStatus = state.filters.request_status ?? "ALL";
  draft.usageCompleteness = state.filters.usage_completeness ?? "ALL";
  draft.usageFinality = state.filters.usage_finality ?? "ALL";
  draft.ratingStatus = state.filters.rating_status ?? "ALL";
  draft.currency = state.filters.currency_code ?? "ALL";
  validationError.value = "";
}

watch(() => props.state, hydrate, { deep: true, immediate: true });

const allOption = computed(() => ({ value: "ALL", label: t("costPage.filter.all") }));

function facetOptions(
  values: Array<{ id: number; snapshot_label: string; request_count: number }>,
  current: number | null | undefined,
) {
  const options = values.map((item) => ({
    value: String(item.id),
    label: `${item.snapshot_label} · #${item.id} · ${item.request_count}`,
  }));
  if (current && !values.some((item) => item.id === current)) {
    options.unshift({
      value: String(current),
      label: `${t("costPage.filter.snapshotUnavailable")} · #${current}`,
    });
  }
  return [allOption.value, ...options];
}

const apiKeyOptions = computed(() =>
  facetOptions(props.facets?.facets.api_keys ?? [], props.state.filters.api_key_id),
);
const providerOptions = computed(() =>
  facetOptions(props.facets?.facets.providers ?? [], props.state.filters.provider_id),
);
const modelOptions = computed(() =>
  facetOptions(props.facets?.facets.models ?? [], props.state.filters.model_id),
);
const channelTypeOptions = computed(() => [
  allOption.value,
  ...Array.from(new Set((props.facets?.facets.channel_apis ?? []).map((item) => item.channel_type)))
    .map((value) => ({ value, label: value })),
]);
const channelApiOptions = computed(() => [
  allOption.value,
  ...Array.from(new Set((props.facets?.facets.channel_apis ?? [])
    .filter((item) => draft.channelType === "ALL" || item.channel_type === draft.channelType)
    .map((item) => item.api_id)))
    .map((value) => ({ value, label: value })),
]);
const logicalModelOptions = computed(() => {
  const values = props.facets?.facets.logical_models ?? [];
  const current = props.state.filters.logical_model_id;
  const options = values.map((item) => ({
    value: String(item.id),
    label: `${item.snapshot_label} · #${item.id} · ${item.request_count}${item.exists ? "" : ` · ${t("costPage.filter.deletedSnapshot")}`}`,
  }));
  if (current && !values.some((item) => item.id === current)) {
    options.unshift({
      value: String(current),
      label: `${t("costPage.filter.snapshotUnavailable")} · #${current}`,
    });
  }
  return [allOption.value, ...options];
});
const currencyOptions = computed(() => [
  {
    value: "ALL",
    label: t("costPage.filter.currencyPartition"),
  },
  ...(props.facets?.facets.currencies ?? []).map((item) => ({
    value: item.currency_code,
    label: `${item.currency_code} · ${item.request_count}`,
  })),
]);

const intervalOptions = computed(() => [
  { value: "AUTO", label: t("costPage.interval.auto") },
  { value: "MINUTE", label: t("costPage.interval.minute") },
  { value: "HOUR", label: t("costPage.interval.hour") },
  { value: "DAY", label: t("costPage.interval.day") },
  { value: "MONTH", label: t("costPage.interval.month") },
]);
const topNOptions = [5, 10, 20].map((value) => ({
  value: String(value),
  label: String(value),
}));
const protocolOptions = computed(() => [
  allOption.value,
  ...["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"].map((value) => ({
    value,
    label: value,
  })),
]);
const requestedNamespaceOptions = computed(() => [
  allOption.value,
  ...["DIRECT", "LOGICAL", "UNKNOWN"].map((value) => ({ value, label: value })),
]);
const requestedVariantOptions = computed(() => [
  allOption.value,
  ...["BASE", "SUFFIX", "UNKNOWN"].map((value) => ({ value, label: value })),
]);

const logicalFilterChips = computed(() =>
  [
    {
      key: "logical_model_id" as const,
      label: t("costPage.filter.logicalModel"),
      value: props.state.filters.logical_model_id
        ? `#${props.state.filters.logical_model_id}`
        : null,
    },
    {
      key: "requested_model_namespace" as const,
      label: t("costPage.filter.requestedNamespace"),
      value: props.state.filters.requested_model_namespace ?? null,
    },
    {
      key: "requested_model_variant" as const,
      label: t("costPage.filter.requestedVariant"),
      value: props.state.filters.requested_model_variant ?? null,
    },
  ].filter((item): item is typeof item & { value: string } => item.value !== null),
);

function clearLogicalFilter(
  key:
    | "logical_model_id"
    | "requested_model_namespace"
    | "requested_model_variant",
): void {
  emit("apply", { filters: { [key]: undefined } });
}
const modelKindOptions = computed(() => [
  allOption.value,
  { value: "CHAT", label: t("modelKinds.CHAT") },
  { value: "EMBEDDING", label: t("modelKinds.EMBEDDING") },
  { value: "RERANK", label: t("modelKinds.RERANK") },
]);
const requestStatusOptions = computed(() => [
  allOption.value,
  { value: "SUCCESS", label: t("costPage.requestStatus.success") },
  { value: "ERROR", label: t("costPage.requestStatus.error") },
  { value: "CANCELLED", label: t("costPage.requestStatus.cancelled") },
]);
const completenessOptions = computed(() => [
  allOption.value,
  { value: "COMPLETE", label: t("costPage.usageCompleteness.complete") },
  { value: "PARTIAL", label: t("costPage.usageCompleteness.partial") },
]);
const finalityOptions = computed(() => [
  allOption.value,
  { value: "FINAL", label: t("costPage.usageFinality.final") },
  { value: "NON_FINAL", label: t("costPage.usageFinality.nonFinal") },
]);
const ratingOptions = computed(() => [
  allOption.value,
  { value: "RATED", label: t("costPage.ratingStatus.rated") },
  { value: "PARTIALLY_RATED", label: t("costPage.ratingStatus.partiallyRated") },
  { value: "UNRATED", label: t("costPage.ratingStatus.unrated") },
  { value: "RATING_FAILED", label: t("costPage.ratingStatus.ratingFailed") },
  { value: "NOT_BILLABLE", label: t("costPage.ratingStatus.notBillable") },
]);

function optionalId(value: string): number | undefined {
  if (value === "ALL") return undefined;
  const parsed = Number(value);
  return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : undefined;
}

function optionalClosed<T extends string>(value: string): T | undefined {
  return value === "ALL" ? undefined : (value as T);
}

function apply(): void {
  const timezone = draft.timezone.trim();
  if (timezone && !resolveBrowserCostTimezone(timezone)) {
    validationError.value = t("costPage.filter.invalidTimezone");
    return;
  }
  const inputTimezone = timezone || resolveBrowserCostTimezone();
  const start = inputTimezone
    ? parseCostDatetimeInput(draft.start, inputTimezone)
    : null;
  const end = inputTimezone
    ? parseCostDatetimeInput(draft.end, inputTimezone)
    : null;
  if (start === null || end === null || end <= start) {
    validationError.value = t("costPage.filter.invalidRange");
    return;
  }
  validationError.value = "";
  const filters: CostAnalysisFilter = {
    api_key_id: optionalId(draft.apiKeyId),
    provider_id: optionalId(draft.providerId),
    model_id: optionalId(draft.modelId),
    channel_type: optionalClosed(draft.channelType),
    api_id: optionalClosed(draft.apiId),
    logical_model_id: optionalId(draft.logicalModelId),
    requested_model_namespace: optionalClosed(draft.requestedNamespace),
    requested_model_variant: optionalClosed(draft.requestedVariant),
    downstream_protocol: optionalClosed(draft.downstreamProtocol),
    upstream_protocol: optionalClosed(draft.upstreamProtocol),
    model_kind: optionalClosed(draft.modelKind),
    request_status: optionalClosed(draft.requestStatus),
    usage_completeness: optionalClosed(draft.usageCompleteness),
    usage_finality: optionalClosed(draft.usageFinality),
    rating_status: optionalClosed(draft.ratingStatus),
    currency_code: optionalClosed(draft.currency),
  };
  emit("apply", {
    range: { start_time: start, end_time: end },
    timezone: timezone || undefined,
    filters,
    interval: draft.interval as CostAnalysisInterval,
    top_n: Number(draft.topN) as CostAnalysisTopN,
  });
}

function reset(): void {
  const end = Date.now();
  emit("apply", {
    range: { start_time: end - COST_ANALYSIS_DEFAULT_RANGE_MS, end_time: end },
    timezone: resolveBrowserCostTimezone(),
    filters: {
      api_key_id: undefined,
      provider_id: undefined,
      model_id: undefined,
      channel_type: undefined,
      api_id: undefined,
      logical_model_id: undefined,
      requested_model_namespace: undefined,
      requested_model_variant: undefined,
      downstream_protocol: undefined,
      upstream_protocol: undefined,
      model_kind: undefined,
      request_status: undefined,
      usage_completeness: undefined,
      usage_finality: undefined,
      rating_status: undefined,
      currency_code: undefined,
    },
    interval: "AUTO",
    top_n: 5,
    cursor: undefined,
  });
}

function applyPreset(days: number): void {
  const end = Date.now();
  emit("apply", {
    range: { start_time: end - days * 24 * 60 * 60 * 1_000, end_time: end },
  });
}
</script>

<template>
  <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5" aria-labelledby="cost-filter-title">
    <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
      <div>
        <h2 id="cost-filter-title" class="text-sm font-semibold text-gray-900">
          {{ t("costPage.filter.title") }}
        </h2>
        <p class="mt-1 text-xs text-gray-500">{{ t("costPage.filter.description") }}</p>
      </div>
      <div class="grid grid-cols-4 gap-1 rounded-lg bg-gray-50 p-1">
        <Button variant="ghost" size="sm" :disabled="disabled" @click="applyPreset(1)">{{ t("costPage.filter.preset24Hours") }}</Button>
        <Button variant="ghost" size="sm" :disabled="disabled" @click="applyPreset(7)">{{ t("costPage.filter.preset7Days") }}</Button>
        <Button variant="ghost" size="sm" :disabled="disabled" @click="applyPreset(30)">{{ t("costPage.filter.preset30Days") }}</Button>
        <Button variant="ghost" size="sm" :disabled="disabled" @click="applyPreset(90)">{{ t("costPage.filter.preset90Days") }}</Button>
      </div>
    </div>

    <div v-if="logicalFilterChips.length" class="mt-3 flex flex-wrap gap-2" :aria-label="t('costPage.filter.appliedLogicalFilters')">
      <Button
        v-for="chip in logicalFilterChips"
        :key="chip.key"
        variant="ghost"
        size="sm"
        class="h-auto rounded-full p-0"
        :aria-label="t('costPage.filter.removeFilter', { label: chip.label })"
        @click="clearLogicalFilter(chip.key)"
      >
        <Badge variant="outline" class="gap-1 bg-gray-50 font-normal">
          <span class="text-gray-500">{{ chip.label }}:</span>
          <span class="font-mono text-gray-800">{{ chip.value }}</span>
          <span aria-hidden="true">×</span>
        </Badge>
      </Button>
    </div>

    <div class="mt-4 grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-4">
      <div class="space-y-1.5">
        <Label for="cost-start-time">{{ t("costPage.filter.start") }}</Label>
        <Input id="cost-start-time" v-model="draft.start" type="datetime-local" step="0.001" :disabled="disabled" />
      </div>
      <div class="space-y-1.5">
        <Label for="cost-end-time">{{ t("costPage.filter.end") }}</Label>
        <Input id="cost-end-time" v-model="draft.end" type="datetime-local" step="0.001" :disabled="disabled" />
      </div>
      <div class="space-y-1.5">
        <Label for="cost-timezone">{{ t("costPage.filter.timezone") }}</Label>
        <Input id="cost-timezone" v-model="draft.timezone" :placeholder="t('costPage.filter.serverTimezone')" :disabled="disabled" />
      </div>
      <CostFilterSelect id="cost-currency" v-model="draft.currency" :label="t('costPage.filter.currency')" :options="currencyOptions" :disabled="disabled || loading" />
      <CostFilterSelect id="cost-api-key" v-model="draft.apiKeyId" :label="t('costPage.filter.apiKey')" :options="apiKeyOptions" :disabled="disabled || loading" />
      <CostFilterSelect id="cost-provider" v-model="draft.providerId" :label="t('costPage.filter.provider')" :options="providerOptions" :disabled="disabled || loading" />
      <CostFilterSelect id="cost-model" v-model="draft.modelId" :label="t('costPage.filter.model')" :options="modelOptions" :disabled="disabled || loading" />
      <CostFilterSelect id="cost-channel-type" v-model="draft.channelType" :label="t('costPage.filter.channelType')" :options="channelTypeOptions" :disabled="disabled || loading" />
      <CostFilterSelect id="cost-channel-api" v-model="draft.apiId" :label="t('costPage.filter.channelApi')" :options="channelApiOptions" :disabled="disabled || loading" />
      <CostFilterSelect id="cost-logical-model" v-model="draft.logicalModelId" :label="t('costPage.filter.logicalModel')" :options="logicalModelOptions" :disabled="disabled || loading" />
    </div>

    <div v-if="facets" class="mt-3 grid grid-cols-1 gap-2 sm:grid-cols-3" aria-label="Logical request namespace coverage">
      <div class="rounded-lg bg-gray-50 px-3 py-2 text-xs"><span class="text-gray-500">{{ t("costPage.filter.directRequests") }}</span><span class="ml-2 font-mono text-gray-900">{{ facets.facets.direct_request_count }}</span></div>
      <div class="rounded-lg bg-gray-50 px-3 py-2 text-xs"><span class="text-gray-500">{{ t("costPage.filter.unresolvedLogicalRequests") }}</span><span class="ml-2 font-mono text-gray-900">{{ facets.facets.unresolved_logical_request_count }}</span></div>
      <div class="rounded-lg bg-gray-50 px-3 py-2 text-xs"><span class="text-gray-500">{{ t("costPage.filter.unknownNamespaceRequests") }}</span><span class="ml-2 font-mono text-gray-900">{{ facets.facets.unknown_namespace_request_count }}</span></div>
    </div>

    <Collapsible v-model:open="advancedOpen" class="mt-4 rounded-lg border border-gray-100 bg-gray-50/60">
      <CollapsibleTrigger class="px-3 py-2 text-sm font-medium text-gray-700">
        {{ t("costPage.filter.advanced") }}
      </CollapsibleTrigger>
      <CollapsibleContent>
        <div class="grid grid-cols-1 gap-3 border-t border-gray-100 p-3 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4">
          <CostFilterSelect id="cost-downstream" v-model="draft.downstreamProtocol" :label="t('costPage.filter.downstreamProtocol')" :options="protocolOptions" :disabled="disabled" />
          <CostFilterSelect id="cost-upstream" v-model="draft.upstreamProtocol" :label="t('costPage.filter.upstreamProtocol')" :options="protocolOptions" :disabled="disabled" />
          <CostFilterSelect id="cost-model-kind" v-model="draft.modelKind" :label="t('costPage.filter.modelKind')" :options="modelKindOptions" :disabled="disabled" />
          <CostFilterSelect id="cost-request-status" v-model="draft.requestStatus" :label="t('costPage.filter.requestStatus')" :options="requestStatusOptions" :disabled="disabled" />
          <CostFilterSelect id="cost-usage-completeness" v-model="draft.usageCompleteness" :label="t('costPage.filter.usageCompleteness')" :options="completenessOptions" :disabled="disabled" />
          <CostFilterSelect id="cost-usage-finality" v-model="draft.usageFinality" :label="t('costPage.filter.usageFinality')" :options="finalityOptions" :disabled="disabled" />
          <CostFilterSelect id="cost-rating-status" v-model="draft.ratingStatus" :label="t('costPage.filter.ratingStatus')" :options="ratingOptions" :disabled="disabled" />
          <CostFilterSelect id="cost-requested-namespace" v-model="draft.requestedNamespace" :label="t('costPage.filter.requestedNamespace')" :options="requestedNamespaceOptions" :disabled="disabled" />
          <CostFilterSelect id="cost-requested-variant" v-model="draft.requestedVariant" :label="t('costPage.filter.requestedVariant')" :options="requestedVariantOptions" :disabled="disabled" />
          <CostFilterSelect id="cost-interval" v-model="draft.interval" :label="t('costPage.filter.interval')" :options="intervalOptions" :disabled="disabled" />
          <CostFilterSelect id="cost-top-n" v-model="draft.topN" :label="t('costPage.filter.topN')" :options="topNOptions" :disabled="disabled" />
        </div>
      </CollapsibleContent>
    </Collapsible>

    <p v-if="validationError" class="mt-3 text-sm text-red-700" role="alert">
      {{ validationError }}
    </p>
    <div class="mt-4 flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
      <Button variant="outline" class="w-full sm:w-auto" :disabled="disabled" @click="reset">
        <FilterX class="h-4 w-4" />
        {{ t("costPage.filter.reset") }}
      </Button>
      <Button class="w-full sm:w-auto" :disabled="disabled" @click="apply">
        <Filter class="h-4 w-4" />
        {{ t("costPage.filter.apply") }}
      </Button>
    </div>
  </section>
</template>
