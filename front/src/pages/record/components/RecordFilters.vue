<template>
  <section class="shrink-0 rounded-xl border border-gray-200/80 bg-white p-3.5 shadow-2xs" data-record-filters>
    <FieldGroup class="grid grid-cols-2 gap-2.5 lg:grid-cols-3 2xl:grid-cols-[repeat(5,minmax(0,1fr))_minmax(15rem,1.45fr)] [&_[data-history-trigger]_svg]:text-gray-400">
      <ProviderModelFilter
        data-record-filter="model_id"
        :provider-id="filters.provider_id"
        :model-id="filters.model_id"
        :providers="providerOptions"
        :models="modelOptions"
        @select="$emit('selectFilter', $event)"
      />
      <FilterSelect
        data-record-filter="logical_model_id"
        :label="t('recordPage.filter.logicalModelIdLabel')"
        :model-value="filters.logical_model_id || 'ALL'"
        :options="withAll(logicalModelOptions)"
        @update:model-value="select('logical_model_id', $event === 'ALL' ? '' : $event)"
      />
      <slot name="user-filter" />
      <FilterSelect
        data-record-filter="status"
        :label="t('recordPage.filter.statusLabel')"
        :model-value="filters.status"
        :options="statusOptions"
        @update:model-value="select('status', $event)"
      />
      <FilterSelect
        data-record-filter="request_source"
        :label="t('recordPage.filter.requestSourceLabel')"
        :model-value="filters.request_source"
        :options="requestSourceOptions"
        @update:model-value="select('request_source', $event)"
      />
      <Field class="col-span-2 min-w-0 gap-1 lg:col-span-1">
        <FieldLabel class="text-xs font-normal text-gray-500">{{ t("selfRecords.timeRange") }}</FieldLabel>
        <SelfRecordDateTimeRangePicker
          :from="formatRecordDatetimeLocalValue(filters.received_at_from)"
          :to="formatRecordDatetimeLocalValue(filters.received_at_to)"
          :invalid="timeError"
          @apply="applyTimeRange"
        />
      </Field>
    </FieldGroup>

    <div class="mt-3 flex flex-wrap items-center justify-between gap-2 border-t border-gray-100 pt-2.5">
      <div v-if="appliedChips.length" class="flex min-w-0 flex-wrap items-center gap-1.5">
        <Button
          v-for="chip in appliedChips"
          :key="chip.key"
          variant="secondary"
          size="sm"
          class="h-6 max-w-64 gap-1 rounded-full border border-gray-200/80 bg-gray-50 px-2.5 text-[11px] font-normal text-gray-700 hover:bg-gray-100 hover:text-gray-900"
          @click="$emit('removeFilter', chip.key)"
        >
          <span class="truncate">{{ chip.label }}: {{ chip.value }}</span>
          <X class="size-3 shrink-0 text-gray-400" />
        </Button>
      </div>
      <span v-else class="text-xs text-gray-400" />

      <div class="flex items-center gap-1.5">
        <HelpHint v-if="timeError" class="self-center text-red-600" :label="t('selfRecords.invalidTime')" :content="t('selfRecords.invalidTime')" />
        <Button
          size="sm"
          class="h-8 rounded-md bg-gray-900 px-3 text-xs font-medium text-white shadow-none hover:bg-gray-800"
          :disabled="timeError"
          @click="$emit('apply')"
        >
          {{ t("recordPage.filter.applyButton") }}
        </Button>
        <Button
          variant="outline"
          size="sm"
          class="h-8 rounded-md border-gray-200 bg-white px-2.5 text-xs font-medium text-gray-600 shadow-none hover:bg-gray-50 hover:text-gray-900"
          :disabled="!activeFilterCount"
          @click="$emit('reset')"
        >
          {{ t("recordPage.filter.resetButton") }}
        </Button>
        <Button
          variant="outline"
          size="sm"
          class="h-8 gap-1.5 rounded-md border-gray-200 bg-white px-2.5 text-xs font-medium text-gray-700 shadow-none hover:bg-gray-50 hover:text-gray-900"
          @click="$emit('toggleAdvanced')"
        >
          <SlidersHorizontal class="size-3.5 text-gray-500" />
          {{ t("recordPage.filter.advancedFilters") }}
          <Badge v-if="advancedActiveFilterCount" variant="secondary" class="h-4 rounded-full bg-gray-900 px-1.5 text-[10px] text-white">
            {{ advancedActiveFilterCount }}
          </Badge>
        </Button>
      </div>
    </div>

    <Sheet :open="advancedOpen" @update:open="syncAdvanced">
      <SheetContent side="right" class="w-full gap-0 overflow-hidden bg-white p-0 sm:max-w-2xl">
        <SheetHeader class="border-b border-gray-100 px-4 py-3.5 sm:px-6">
          <SheetTitle class="text-sm font-semibold text-gray-900">{{ t("recordPage.filter.advancedFilters") }}</SheetTitle>
        </SheetHeader>
        <div class="min-h-0 flex-1 overflow-y-auto px-4 py-5 sm:px-6">
          <FieldGroup class="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <slot name="key-filter" />
            <FilterSelect data-record-filter="request_transform_status" :label="t('recordPage.filter.requestTransformStatusLabel')" :model-value="filters.request_transform_status" :options="transformStatusOptions" @update:model-value="select('request_transform_status', $event)" />
            <FilterSelect data-record-filter="response_transform_status" :label="t('recordPage.filter.responseTransformStatusLabel')" :model-value="filters.response_transform_status" :options="transformStatusOptions" @update:model-value="select('response_transform_status', $event)" />
            <FilterSelect :label="t('recordPage.filter.moneyMetricLabel')" :model-value="filters.money_metric" :options="moneyOptions" @update:model-value="select('money_metric', $event)" />
            <FilterInput :label="t('recordPage.filter.requestIdLabel')" :model-value="filters.request_id" mono @update:model-value="update('request_id', $event)" />
            <FilterInput :label="t('recordPage.filter.clientRequestIdLabel')" :model-value="filters.client_request_id" mono @update:model-value="update('client_request_id', $event)" />
            <FilterSelect :label="t('recordPage.filter.channelTypeLabel')" :model-value="filters.channel_type" :options="channelTypeOptions" @update:model-value="select('channel_type', $event)" />
            <FilterSelect :label="t('recordPage.filter.apiIdLabel')" :model-value="filters.api_id" :options="channelApiOptions" @update:model-value="select('api_id', $event)" />
            <FilterSelect :label="t('recordPage.filter.providerCredentialIdLabel')" :model-value="filters.provider_credential_id || 'ALL'" :options="withAll(credentialOptions)" @update:model-value="select('provider_credential_id', $event === 'ALL' ? '' : $event)" />
            <FilterSelect :label="t('recordPage.filter.operationLabel')" :model-value="filters.operation" :options="operationOptions" @update:model-value="select('operation', $event)" />
            <FilterSelect :label="t('recordPage.filter.downstreamProtocolLabel')" :model-value="filters.downstream_protocol" :options="protocolOptions" @update:model-value="select('downstream_protocol', $event)" />
            <FilterSelect :label="t('recordPage.filter.requestedNamespaceLabel')" :model-value="filters.requested_model_namespace" :options="requestedNamespaceOptions" @update:model-value="select('requested_model_namespace', $event)" />
            <FilterSelect :label="t('recordPage.filter.requestedVariantLabel')" :model-value="filters.requested_model_variant" :options="requestedVariantOptions" @update:model-value="select('requested_model_variant', $event)" />
            <FilterSelect :label="t('recordPage.filter.visibilityLabel')" :model-value="filters.visibility" :options="visibilityOptions" @update:model-value="select('visibility', $event)" />
            <FilterSelect :label="t('recordPage.filter.errorCodeLabel')" :model-value="filters.error_code" :options="errorCodeOptions" @update:model-value="select('error_code', $event)" />
            <FilterInput :label="t('recordPage.filter.durationMinLabel')" :model-value="filters.total_duration_ms_min" inputmode="numeric" suffix="ms" @update:model-value="update('total_duration_ms_min', $event)" />
            <FilterInput :label="t('recordPage.filter.durationMaxLabel')" :model-value="filters.total_duration_ms_max" inputmode="numeric" suffix="ms" @update:model-value="update('total_duration_ms_max', $event)" />
            <FilterSelect :label="t('recordPage.filter.adjustmentLabel')" :model-value="filters.has_pricing_adjustment" :options="adjustmentOptions" @update:model-value="select('has_pricing_adjustment', $event)" />
          </FieldGroup>
        </div>
        <SheetFooter class="border-t border-gray-100 bg-gray-50/40 px-4 py-3 sm:flex-row sm:justify-between sm:px-6">
          <Button variant="outline" size="sm" class="h-8 border-gray-200 bg-white text-xs shadow-none" :disabled="!activeFilterCount" @click="$emit('reset')">
            {{ t("recordPage.filter.resetButton") }}
          </Button>
          <Button size="sm" class="h-8 bg-gray-900 px-4 text-xs text-white shadow-none hover:bg-gray-800" :disabled="timeError" @click="$emit('apply')">
            {{ t("recordPage.filter.applyButton") }}
          </Button>
        </SheetFooter>
      </SheetContent>
    </Sheet>
  </section>
</template>

<script setup lang="ts">
import { computed, defineComponent, h } from "vue";
import { useI18n } from "vue-i18n";
import { SlidersHorizontal, X } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Sheet, SheetContent, SheetFooter, SheetHeader, SheetTitle } from "@/components/ui/sheet";
import { REQUEST_TRANSFORM_STATUSES } from "@/services/types/records";
import type { FilterOption, RecordFilters } from "../types";
import {
  DEFAULT_RECORD_FILTERS,
  RECORD_ADVANCED_FILTER_KEYS,
  RECORD_ERROR_CODES,
  formatRecordDatetimeLocalValue,
} from "../composables/useRecordQuery";
import SelfRecordDateTimeRangePicker from "@/pages/account-record/SelfRecordDateTimeRangePicker.vue";
import { recordTimeBounds } from "@/pages/account-record/recordState";
import HelpHint from "@/components/HelpHint.vue";
import ProviderModelFilter from "@/components/ProviderModelFilter.vue";

const props = defineProps<{
  filters: RecordFilters;
  appliedFilters: RecordFilters;
  advancedOpen: boolean;
  providerOptions: FilterOption[];
  modelOptions: FilterOption[];
  logicalModelOptions: FilterOption[];
  credentialOptions: FilterOption[];
}>();
const emit = defineEmits<{
  updateFilter: [key: keyof RecordFilters, value: string];
  selectFilter: [filters: Partial<RecordFilters>];
  toggleAdvanced: [];
  apply: [];
  reset: [];
  removeFilter: [key: keyof RecordFilters];
}>();

const { t, te } = useI18n();
const timeError = computed(() => recordTimeBounds(
  formatRecordDatetimeLocalValue(props.filters.received_at_from),
  formatRecordDatetimeLocalValue(props.filters.received_at_to),
) === null);
const update = (key: keyof RecordFilters, value: string) => emit("updateFilter", key, value);
const select = (key: keyof RecordFilters, value: string) => emit("selectFilter", { [key]: value } as Partial<RecordFilters>);
const applyTimeRange = (from: string, to: string) => {
  emit("selectFilter", { received_at_from: from, received_at_to: to });
};
const all = (): FilterOption => ({ value: "ALL", label: t("recordPage.filter.all") });
const withAll = (options: FilterOption[]) => [all(), ...options];
const enumLabel = (value: string): string => {
  const key = `recordPage.diagnostics.enum.${value}`;
  if (te(key)) return t(key);
  return t("common.notAvailable");
};
const rawOptions = (values: readonly string[]): FilterOption[] => [all(), ...values.map((value) => ({ value, label: enumLabel(value) }))];
const activeFilterCount = computed(() =>
  (Object.keys(DEFAULT_RECORD_FILTERS) as Array<keyof RecordFilters>)
    .filter((key) => props.filters[key] !== DEFAULT_RECORD_FILTERS[key]).length,
);
const advancedActiveFilterCount = computed(() =>
  RECORD_ADVANCED_FILTER_KEYS.filter((key) => props.filters[key] !== DEFAULT_RECORD_FILTERS[key]).length,
);
const moneyOptions = computed(() => ["VALUATION", "COST", "WALLET_DEBIT"].map(value => ({ value, label: t(`recordMoneyLabels.metrics.${value}`) })));
const adjustmentOptions = computed(() => [all(), { value: "true", label: t("common.yes") }, { value: "false", label: t("common.no") }]);
const transformStatusOptions = computed(() => [all(), ...REQUEST_TRANSFORM_STATUSES.map(value => ({ value, label: t(`recordDiagnosticLabels.statuses.${value}`) }))]);
const statusOptions = computed(() => rawOptions(["SUCCESS", "ERROR", "CANCELLED"]));
const requestSourceOptions = computed<FilterOption[]>(() => [
  all(),
  { value: "STANDARD", label: t("recordPage.filter.standardRequests") },
  { value: "ADMIN_DIAGNOSTIC", label: t("recordPage.filter.diagnosticRequests") },
]);
const operationOptions = computed(() => rawOptions(["CONVERSATION", "IMAGE_GENERATION", "IMAGE_EDIT", "EMBEDDING", "RERANK", "COUNT_TOKENS"]));
const protocolOptions = computed(() => rawOptions(["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"]));
const channelTypeOptions = computed(() => rawOptions(["OPENAI", "ANTHROPIC", "GEMINI", "DEEPSEEK", "CLINEPASS", "CLIPROXYAPI", "SILICONFLOW", "OPENROUTER", "OPENCODE_ZEN", "VERTEX_AI", "OPENAI_COMPATIBLE", "RESPONSES_COMPATIBLE", "ANTHROPIC_COMPATIBLE", "GEMINI_COMPATIBLE"]));
const channelApiOptions = computed(() => rawOptions(["responses", "chat_completions", "images_generations", "images_edits", "embeddings", "messages", "generate_content", "count_tokens", "openai_chat", "openai_embeddings", "rerank"]));
const requestedNamespaceOptions = computed(() => rawOptions(["DIRECT", "LOGICAL"]));
const requestedVariantOptions = computed(() => rawOptions(["BASE", "SUFFIX"]));
const visibilityOptions = computed(() => rawOptions(["not_visible", "headers_committed", "body_started", "unknown"]));
const errorCodeOptions = computed(() => rawOptions(RECORD_ERROR_CODES));
const optionSets = computed<Record<string, FilterOption[]>>(() => ({
  money_metric: moneyOptions.value, has_pricing_adjustment: adjustmentOptions.value,
  request_source: requestSourceOptions.value,
  request_transform_status: transformStatusOptions.value,
  response_transform_status: transformStatusOptions.value,
  provider_id: withAll(props.providerOptions),
  model_id: withAll(props.modelOptions),
  logical_model_id: withAll(props.logicalModelOptions),
  channel_type: channelTypeOptions.value,
  api_id: channelApiOptions.value,
  provider_credential_id: withAll(props.credentialOptions),
  status: statusOptions.value,
  operation: operationOptions.value,
  downstream_protocol: protocolOptions.value,
  requested_model_namespace: requestedNamespaceOptions.value,
  requested_model_variant: requestedVariantOptions.value,
  visibility: visibilityOptions.value,
  error_code: errorCodeOptions.value,
}));
const FILTER_LABEL_KEYS: Record<keyof RecordFilters, string> = {
  money_metric: "moneyMetricLabel", has_pricing_adjustment: "adjustmentLabel",
  view: "statisticsViewLabel", grouping: "statisticsGroupingLabel", group_kind: "statisticsGroupLabel", group_id: "statisticsGroupIdLabel",
  primary_model_id: "primaryModelLabel", response_mode: "responseModeLabel", source: "statisticsSourceLabel", failure_category: "failureCategoryLabel",
  request_source: "requestSourceLabel",
  request_transform_status: "requestTransformStatusLabel",
  response_transform_status: "responseTransformStatusLabel",
  request_id: "requestIdLabel", client_request_id: "clientRequestIdLabel", user_id: "userIdLabel",
  api_key_id: "historicalKeyLabel",
  provider_id: "providerIdLabel", model_id: "modelIdLabel", channel_type: "channelTypeLabel",
  api_id: "apiIdLabel", provider_credential_id: "providerCredentialIdLabel", logical_model_id: "logicalModelIdLabel",
  requested_model_namespace: "requestedNamespaceLabel", requested_model_variant: "requestedVariantLabel",
  operation: "operationLabel", status: "statusLabel", downstream_protocol: "downstreamProtocolLabel",
  visibility: "visibilityLabel", error_code: "errorCodeLabel", received_at_from: "receivedFromLabel",
  received_at_to: "receivedToLabel", total_duration_ms_min: "durationMinLabel",
  total_duration_ms_max: "durationMaxLabel",
};
const appliedChips = computed(() =>
  (Object.keys(DEFAULT_RECORD_FILTERS) as Array<keyof RecordFilters>)
    .filter((key) => props.appliedFilters[key] !== DEFAULT_RECORD_FILTERS[key])
    .map((key) => {
      const raw = props.appliedFilters[key];
      return {
        key,
        label: t(`recordPage.filter.${FILTER_LABEL_KEYS[key]}`),
        value: optionSets.value[key]?.find((option) => option.value === raw)?.label || raw,
      };
    }),
);
const syncAdvanced = (open: boolean) => {
  if (open !== props.advancedOpen) emit("toggleAdvanced");
};

const FilterSelect = defineComponent({
  props: {
    label: { type: String, required: true },
    modelValue: { type: String, required: true },
    options: { type: Array as () => FilterOption[], required: true },
  },
  emits: ["update:modelValue"],
  setup(childProps, { emit: childEmit }) {
    return () => h(Field, { class: "min-w-0 gap-1" }, () => [
      h(FieldLabel, { class: "text-xs font-normal text-gray-500" }, () => childProps.label),
      h(Select, { modelValue: childProps.modelValue, "onUpdate:modelValue": (value: unknown) => childEmit("update:modelValue", String(value)) }, () => [
        h(SelectTrigger, { class: "h-9 min-h-0 sm:h-9 sm:min-h-0 w-full border-gray-200 bg-white text-xs shadow-none", "aria-label": childProps.label }, () => h(SelectValue)),
        h(SelectContent, { bodyLock: false }, () => h(SelectGroup, {}, () => childProps.options.map((option) =>
          h(SelectItem, { key: option.value, value: option.value }, () => option.label),
        ))),
      ]),
    ]);
  },
});

const FilterInput = defineComponent({
  props: {
    label: { type: String, required: true },
    modelValue: { type: String, required: true },
    inputmode: { type: String, default: undefined },
    suffix: { type: String, default: "" },
    mono: { type: Boolean, default: false },
  },
  emits: ["update:modelValue"],
  setup(childProps, { emit: childEmit }) {
    return () => h(Field, { class: "min-w-0 gap-1" }, () => [
      h(FieldLabel, { class: "text-xs font-normal text-gray-500" }, () => childProps.label),
      h("div", { class: "relative" }, [
        h(Input, {
          modelValue: childProps.modelValue,
          "aria-label": childProps.label,
          inputmode: childProps.inputmode,
          class: ["h-9 w-full border-gray-200 bg-white shadow-none", childProps.mono && "font-mono text-xs", childProps.suffix && "pr-12"],
          "onUpdate:modelValue": (value: unknown) => childEmit("update:modelValue", String(value)),
        }),
        childProps.suffix ? h("span", { class: "pointer-events-none absolute inset-y-0 right-3 flex items-center text-xs text-gray-400" }, childProps.suffix) : null,
      ]),
    ]);
  },
});
</script>
