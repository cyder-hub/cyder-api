<template>
  <section class="border-b border-border pb-4">
    <div class="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-4">
      <ProviderModelFilter
        :provider-id="filters.provider_id"
        :model-id="filters.model_id"
        :providers="providerOptions"
        :models="modelOptions"
        @select="$emit('selectFilter', $event)"
      />
      <FilterSelect
        :label="t('recordPage.filter.userIdLabel')"
        :model-value="filters.user_id || 'ALL'"
        :options="withAll(userOptions)"
        @update:model-value="select('user_id', $event === 'ALL' ? '' : $event)"
      />
      <FilterSelect
        :label="t('recordPage.filter.statusLabel')"
        :model-value="filters.status"
        :options="statusOptions"
        @update:model-value="select('status', $event)"
      />
      <FilterSelect data-record-filter="request_transform_status" :label="t('recordPage.filter.requestTransformStatusLabel')" :model-value="filters.request_transform_status" :options="transformStatusOptions" @update:model-value="select('request_transform_status', $event)" />
      <FilterSelect data-record-filter="response_transform_status" :label="t('recordPage.filter.responseTransformStatusLabel')" :model-value="filters.response_transform_status" :options="transformStatusOptions" @update:model-value="select('response_transform_status', $event)" />
      <slot name="key-filter" />
      <FilterSelect :label="t('recordPage.filter.moneyMetricLabel')" :model-value="filters.money_metric" :options="moneyOptions" @update:model-value="select('money_metric', $event)" />
      <FilterSelect
        :label="t('recordPage.filter.requestSourceLabel')"
        :model-value="filters.request_source"
        :options="requestSourceOptions"
        @update:model-value="select('request_source', $event)"
      />
      <FilterSelect
        :label="t('recordPage.filter.logicalModelIdLabel')"
        :model-value="filters.logical_model_id || 'ALL'"
        :options="withAll(logicalModelOptions)"
        @update:model-value="select('logical_model_id', $event === 'ALL' ? '' : $event)"
      />
    </div>
    <div class="mt-2 flex flex-wrap items-center gap-2">
      <Input :model-value="userSearch" class="w-full sm:w-64" :aria-label="t('recordPage.filter.searchUsers')" :placeholder="t('recordPage.filter.searchUsers')" @update:model-value="$emit('updateUserSearch', String($event))" @keydown.enter="$emit('searchUsers')" />
      <Button variant="outline" size="sm" @click="$emit('searchUsers')">{{ t('recordPage.filter.searchUsers') }}</Button>
      <Button v-if="moreUsers" variant="ghost" size="sm" @click="$emit('moreUsers')">{{ t('recordPage.filter.moreUsers') }}</Button>
    </div>

    <div class="mt-3 flex flex-wrap items-center justify-between gap-3">
      <div v-if="appliedChips.length" class="flex min-w-0 flex-wrap gap-1.5">
        <Button
          v-for="chip in appliedChips"
          :key="chip.key"
          variant="secondary"
          size="sm"
          class="h-7 max-w-64 gap-1 px-2 font-normal"
          @click="$emit('removeFilter', chip.key)"
        >
          <span class="truncate">{{ chip.label }}: {{ chip.value }}</span>
          <X class="size-3" />
        </Button>
      </div>
      <span v-else />
      <div class="flex gap-2">
        <Button variant="outline" size="sm" :disabled="!activeFilterCount && !resetRequired" @click="$emit('reset')">
          {{ t("recordPage.filter.resetButton") }}
        </Button>
        <Button variant="outline" size="sm" @click="$emit('toggleAdvanced')">
          <SlidersHorizontal class="size-4" />
          {{ t("recordPage.filter.advancedFilters") }}
          <Badge v-if="advancedActiveFilterCount" variant="secondary">{{ advancedActiveFilterCount }}</Badge>
        </Button>
      </div>
    </div>

    <Sheet :open="advancedOpen" @update:open="syncAdvanced">
      <SheetContent side="right" class="w-full gap-0 overflow-hidden p-0 sm:max-w-2xl">
        <SheetHeader class="border-b border-border px-4 py-4 sm:px-6">
          <SheetTitle>{{ t("recordPage.filter.advancedFilters") }}</SheetTitle>
        </SheetHeader>
        <div class="min-h-0 flex-1 overflow-y-auto px-4 py-5 sm:px-6">
          <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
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
            <FilterInput :label="t('recordPage.filter.receivedFromLabel')" :model-value="formatRecordDatetimeLocalValue(filters.received_at_from)" type="datetime-local" @update:model-value="update('received_at_from', $event)" />
            <FilterInput :label="t('recordPage.filter.receivedToLabel')" :model-value="formatRecordDatetimeLocalValue(filters.received_at_to)" type="datetime-local" @update:model-value="update('received_at_to', $event)" />
            <FilterInput :label="t('recordPage.filter.durationMinLabel')" :model-value="filters.total_duration_ms_min" inputmode="numeric" suffix="ms" @update:model-value="update('total_duration_ms_min', $event)" />
            <FilterInput :label="t('recordPage.filter.durationMaxLabel')" :model-value="filters.total_duration_ms_max" inputmode="numeric" suffix="ms" @update:model-value="update('total_duration_ms_max', $event)" />
            <FilterSelect :label="t('recordPage.filter.adjustmentLabel')" :model-value="filters.has_pricing_adjustment" :options="adjustmentOptions" @update:model-value="select('has_pricing_adjustment', $event)" />
            <FilterInput :label="t('recordPage.filter.amountMinLabel')" :model-value="filters.amount_min" inputmode="decimal" @update:model-value="update('amount_min', $event)" />
            <FilterInput :label="t('recordPage.filter.amountMaxLabel')" :model-value="filters.amount_max" inputmode="decimal" @update:model-value="update('amount_max', $event)" />
            <FilterInput :label="t('recordPage.filter.knownTokensMinLabel')" :model-value="filters.known_token_lower_bound_min" inputmode="numeric" @update:model-value="update('known_token_lower_bound_min', $event)" />
            <FilterInput :label="t('recordPage.filter.knownTokensMaxLabel')" :model-value="filters.known_token_lower_bound_max" inputmode="numeric" @update:model-value="update('known_token_lower_bound_max', $event)" />
          </div>
        </div>
        <SheetFooter class="border-t border-border px-4 py-4 sm:flex-row sm:justify-between sm:px-6">
          <Button variant="outline" :disabled="!activeFilterCount && !resetRequired" @click="$emit('reset')">{{ t("recordPage.filter.resetButton") }}</Button>
          <Button @click="$emit('apply')">{{ t("recordPage.filter.applyButton") }}</Button>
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
import ProviderModelFilter from "@/components/ProviderModelFilter.vue";

const props = defineProps<{
  filters: RecordFilters;
  appliedFilters: RecordFilters;
  advancedOpen: boolean;
  resetRequired?: boolean;
  providerOptions: FilterOption[];
  modelOptions: FilterOption[];
  logicalModelOptions: FilterOption[];
  userOptions: FilterOption[];
  userSearch: string;
  moreUsers: boolean;
  credentialOptions: FilterOption[];
}>();
const emit = defineEmits<{
  updateFilter: [key: keyof RecordFilters, value: string];
  selectFilter: [filters: Partial<RecordFilters>];
  toggleAdvanced: [];
  apply: [];
  reset: [];
  removeFilter: [key: keyof RecordFilters];
  updateUserSearch: [value: string];
  searchUsers: [];
  moreUsers: [];
}>();

const { t, te } = useI18n();
const update = (key: keyof RecordFilters, value: string) => emit("updateFilter", key, value);
const select = (key: keyof RecordFilters, value: string) => emit("selectFilter", { [key]: value } as Partial<RecordFilters>);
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
const moneyOptions = computed(() => ["VALUATION", "COST", "WALLET_DEBIT"].map(value => ({ value, label: t(`recordV22.metrics.${value}`) })));
const adjustmentOptions = computed(() => [all(), { value: "true", label: t("common.yes") }, { value: "false", label: t("common.no") }]);
const transformStatusOptions = computed(() => [all(), ...REQUEST_TRANSFORM_STATUSES.map(value => ({ value, label: t(`recordV23.statuses.${value}`) }))]);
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
  user_id: withAll(props.userOptions),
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
  money_metric: "moneyMetricLabel", amount_min: "amountMinLabel", amount_max: "amountMaxLabel", has_pricing_adjustment: "adjustmentLabel",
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
  total_duration_ms_max: "durationMaxLabel", known_token_lower_bound_min: "knownTokensMinLabel",
  known_token_lower_bound_max: "knownTokensMaxLabel",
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
    return () => h("label", { class: "flex min-w-0 flex-col gap-1" }, [
      h("span", { class: "text-xs font-medium text-muted-foreground" }, childProps.label),
      h(Select, { modelValue: childProps.modelValue, "onUpdate:modelValue": (value: unknown) => childEmit("update:modelValue", String(value)) }, () => [
        h(SelectTrigger, { class: "h-9 w-full", "aria-label": childProps.label }, () => h(SelectValue)),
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
    type: { type: String, default: "text" },
    inputmode: { type: String, default: undefined },
    suffix: { type: String, default: "" },
    mono: { type: Boolean, default: false },
  },
  emits: ["update:modelValue"],
  setup(childProps, { emit: childEmit }) {
    return () => h("label", { class: "flex min-w-0 flex-col gap-1" }, [
      h("span", { class: "text-xs font-medium text-muted-foreground" }, childProps.label),
      h("div", { class: "relative" }, [
        h(Input, {
          modelValue: childProps.modelValue,
          type: childProps.type,
          inputmode: childProps.inputmode,
          step: childProps.type === "datetime-local" ? "0.001" : undefined,
          class: ["h-9 w-full", childProps.mono && "font-mono text-xs", childProps.suffix && "pr-12"],
          "onUpdate:modelValue": (value: unknown) => childEmit("update:modelValue", String(value)),
        }),
        childProps.suffix ? h("span", { class: "pointer-events-none absolute inset-y-0 right-3 flex items-center text-xs text-muted-foreground" }, childProps.suffix) : null,
      ]),
    ]);
  },
});
</script>
