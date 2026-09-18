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
        :label="t('recordPage.filter.apiKeyIdLabel')"
        :model-value="filters.api_key_id || 'ALL'"
        :options="withAll(apiKeyOptions)"
        @update:model-value="select('api_key_id', $event === 'ALL' ? '' : $event)"
      />
      <FilterSelect
        :label="t('recordPage.filter.statusLabel')"
        :model-value="filters.status"
        :options="statusOptions"
        @update:model-value="select('status', $event)"
      />
      <FilterSelect
        :label="t('recordPage.filter.logicalModelIdLabel')"
        :model-value="filters.logical_model_id || 'ALL'"
        :options="withAll(logicalModelOptions)"
        @update:model-value="select('logical_model_id', $event === 'ALL' ? '' : $event)"
      />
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
        <Button variant="outline" size="sm" :disabled="!activeFilterCount" @click="$emit('reset')">
          {{ t("recordPage.filter.resetButton") }}
        </Button>
        <Button variant="outline" size="sm" @click="$emit('toggleAdvanced')">
          <SlidersHorizontal class="size-4" />
          {{ t("recordPage.filter.advancedFilters") }}
          <Badge v-if="advancedActiveFilterCount" variant="secondary">
            {{ advancedActiveFilterCount }}
          </Badge>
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
            <FilterSelect :label="t('recordPage.filter.upstreamProtocolLabel')" :model-value="filters.upstream_protocol" :options="upstreamProtocolOptions" @update:model-value="select('upstream_protocol', $event)" />
            <FilterSelect :label="t('recordPage.filter.streamModeLabel')" :model-value="filters.stream_mode" :options="streamOptions" @update:model-value="select('stream_mode', $event)" />
            <FilterSelect :label="t('recordPage.filter.requestedNamespaceLabel')" :model-value="filters.requested_model_namespace" :options="requestedNamespaceOptions" @update:model-value="select('requested_model_namespace', $event)" />
            <FilterSelect :label="t('recordPage.filter.requestedVariantLabel')" :model-value="filters.requested_model_variant" :options="requestedVariantOptions" @update:model-value="select('requested_model_variant', $event)" />
            <FilterSelect :label="t('recordPage.filter.terminalStageLabel')" :model-value="filters.terminal_stage" :options="stageOptions" @update:model-value="select('terminal_stage', $event)" />
            <FilterSelect :label="t('recordPage.filter.visibilityLabel')" :model-value="filters.visibility" :options="visibilityOptions" @update:model-value="select('visibility', $event)" />
            <FilterSelect :label="t('recordPage.filter.errorCodeLabel')" :model-value="filters.error_code" :options="errorCodeOptions" @update:model-value="select('error_code', $event)" />
            <FilterInput :label="t('recordPage.filter.receivedFromLabel')" :model-value="formatRecordDatetimeLocalValue(filters.received_at_from)" type="datetime-local" @update:model-value="update('received_at_from', $event)" />
            <FilterInput :label="t('recordPage.filter.receivedToLabel')" :model-value="formatRecordDatetimeLocalValue(filters.received_at_to)" type="datetime-local" @update:model-value="update('received_at_to', $event)" />
            <FilterInput :label="t('recordPage.filter.durationMinLabel')" :model-value="filters.total_duration_ms_min" inputmode="numeric" suffix="ms" @update:model-value="update('total_duration_ms_min', $event)" />
            <FilterInput :label="t('recordPage.filter.durationMaxLabel')" :model-value="filters.total_duration_ms_max" inputmode="numeric" suffix="ms" @update:model-value="update('total_duration_ms_max', $event)" />
            <FilterInput :label="t('recordPage.filter.knownTokensMinLabel')" :model-value="filters.known_token_lower_bound_min" inputmode="numeric" @update:model-value="update('known_token_lower_bound_min', $event)" />
            <FilterInput :label="t('recordPage.filter.knownTokensMaxLabel')" :model-value="filters.known_token_lower_bound_max" inputmode="numeric" @update:model-value="update('known_token_lower_bound_max', $event)" />
            <FilterSelect :label="t('recordPage.filter.transformOutcomeLabel')" :model-value="filters.transform_outcome" :options="transformOutcomeOptions" @update:model-value="select('transform_outcome', $event)" />
            <FilterSelect :label="t('recordPage.filter.transformSegmentLabel')" :model-value="filters.transform_segment" :options="transformSegmentOptions" @update:model-value="select('transform_segment', $event)" />
            <FilterSelect :label="t('recordPage.filter.transformIssueOutcomeLabel')" :model-value="filters.transform_issue_outcome" :options="transformIssueOutcomeOptions" @update:model-value="select('transform_issue_outcome', $event)" />
            <FilterSelect :label="t('recordPage.filter.transformActionLabel')" :model-value="filters.transform_action" :options="transformActionOptions" @update:model-value="select('transform_action', $event)" />
            <FilterSelect :label="t('recordPage.filter.transformReasonCodeLabel')" :model-value="filters.transform_reason_code" :options="transformReasonCodeOptions" @update:model-value="select('transform_reason_code', $event)" />
            <FilterSelect :label="t('recordPage.filter.transformFailureOriginLabel')" :model-value="filters.transform_failure_origin" :options="transformFailureOriginOptions" @update:model-value="select('transform_failure_origin', $event)" />
          </div>
        </div>
        <SheetFooter class="border-t border-border px-4 py-4 sm:flex-row sm:justify-between sm:px-6">
          <Button variant="outline" :disabled="!activeFilterCount" @click="$emit('reset')">
            {{ t("recordPage.filter.resetButton") }}
          </Button>
          <Button @click="$emit('apply')">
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
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Sheet, SheetContent, SheetFooter, SheetHeader, SheetTitle } from "@/components/ui/sheet";
import ProviderModelFilter from "./ProviderModelFilter.vue";
import {
  TRANSFORM_ACTIONS,
  TRANSFORM_DIAGNOSTIC_OUTCOMES,
  TRANSFORM_FAILURE_ORIGINS,
  TRANSFORM_ISSUE_OUTCOMES,
  TRANSFORM_REASON_CODES,
  TRANSFORM_SEGMENTS,
} from "@/services/types";
import type { FilterOption, RecordFilters } from "../types";
import { DEFAULT_RECORD_FILTERS, RECORD_ADVANCED_FILTER_KEYS, formatRecordDatetimeLocalValue } from "../composables/useRecordQuery";

const props = defineProps<{
  filters: RecordFilters;
  appliedFilters: RecordFilters;
  advancedOpen: boolean;
  providerOptions: FilterOption[];
  modelOptions: FilterOption[];
  logicalModelOptions: FilterOption[];
  apiKeyOptions: FilterOption[];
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
const update = (key: keyof RecordFilters, value: string) => emit("updateFilter", key, value);
const select = (key: keyof RecordFilters, value: string) =>
  emit("selectFilter", { [key]: value } as Partial<RecordFilters>);
const all = (): FilterOption => ({ value: "ALL", label: t("recordPage.filter.all") });
const withAll = (options: FilterOption[]) => [all(), ...options];
const enumLabel = (value: string): string => {
  const key = `recordPage.diagnostics.enum.${value}`;
  if (te(key)) return t(key);
  const words = value.toLowerCase().replaceAll("_", " ");
  return words.charAt(0).toUpperCase() + words.slice(1);
};
const rawOptions = (values: string[]): FilterOption[] => [all(), ...values.map((value) => ({ value, label: enumLabel(value) }))];
const transformOptions = (values: readonly string[], allLabel = t("recordPage.filter.all")): FilterOption[] => [
  { value: "ALL", label: allLabel },
  ...values.map((value) => ({ value, label: t(`recordPage.diagnostics.enum.${value}`) })),
];

const activeFilterCount = computed(() =>
  (Object.keys(DEFAULT_RECORD_FILTERS) as Array<keyof RecordFilters>).filter(
    (key) => props.filters[key] !== DEFAULT_RECORD_FILTERS[key],
  ).length,
);
const advancedActiveFilterCount = computed(() =>
  RECORD_ADVANCED_FILTER_KEYS.filter((key) => props.filters[key] !== DEFAULT_RECORD_FILTERS[key]).length,
);

const optionSets = computed<Record<string, FilterOption[]>>(() => ({
  provider_id: withAll(props.providerOptions),
  model_id: withAll(props.modelOptions),
  logical_model_id: withAll(props.logicalModelOptions),
  api_key_id: withAll(props.apiKeyOptions),
  channel_type: channelTypeOptions.value,
  api_id: channelApiOptions.value,
  provider_credential_id: withAll(props.credentialOptions),
}));
const FILTER_LABEL_KEYS: Record<keyof RecordFilters, string> = {
  request_id: "requestIdLabel",
  client_request_id: "clientRequestIdLabel",
  api_key_id: "apiKeyIdLabel",
  provider_id: "providerIdLabel",
  model_id: "modelIdLabel",
  channel_type: "channelTypeLabel",
  api_id: "apiIdLabel",
  provider_credential_id: "providerCredentialIdLabel",
  logical_model_id: "logicalModelIdLabel",
  requested_model_namespace: "requestedNamespaceLabel",
  requested_model_variant: "requestedVariantLabel",
  operation: "operationLabel",
  status: "statusLabel",
  stream_mode: "streamModeLabel",
  downstream_protocol: "downstreamProtocolLabel",
  upstream_protocol: "upstreamProtocolLabel",
  terminal_stage: "terminalStageLabel",
  visibility: "visibilityLabel",
  error_code: "errorCodeLabel",
  received_at_from: "receivedFromLabel",
  received_at_to: "receivedToLabel",
  total_duration_ms_min: "durationMinLabel",
  total_duration_ms_max: "durationMaxLabel",
  known_token_lower_bound_min: "knownTokensMinLabel",
  known_token_lower_bound_max: "knownTokensMaxLabel",
  transform_outcome: "transformOutcomeLabel",
  transform_segment: "transformSegmentLabel",
  transform_issue_outcome: "transformIssueOutcomeLabel",
  transform_action: "transformActionLabel",
  transform_reason_code: "transformReasonCodeLabel",
  transform_failure_origin: "transformFailureOriginLabel",
};
const filterLabel = (key: keyof RecordFilters) => t(`recordPage.filter.${FILTER_LABEL_KEYS[key]}`);
const appliedChips = computed(() =>
  (Object.keys(DEFAULT_RECORD_FILTERS) as Array<keyof RecordFilters>)
    .filter((key) => props.appliedFilters[key] !== DEFAULT_RECORD_FILTERS[key])
    .map((key) => {
      const raw = props.appliedFilters[key];
      return {
        key,
        label: filterLabel(key),
        value: optionSets.value[key]?.find((option) => option.value === raw)?.label || raw,
      };
    }),
);

const syncAdvanced = (open: boolean) => {
  if (open !== props.advancedOpen) emit("toggleAdvanced");
};

const statusOptions = computed(() => rawOptions(["SUCCESS", "ERROR", "CANCELLED"]));
const operationOptions = computed(() => rawOptions(["GENERATION", "EMBEDDING", "RERANK", "COUNT_TOKENS", "MODELS_LIST"]));
const protocolOptions = computed(() => rawOptions(["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"]));
const channelTypeOptions = computed(() => rawOptions(["OPENAI", "ANTHROPIC", "GEMINI", "DEEPSEEK", "CLINEPASS", "VERTEX_AI", "OPENAI_COMPATIBLE", "RESPONSES_COMPATIBLE", "ANTHROPIC_COMPATIBLE", "GEMINI_COMPATIBLE"]));
const channelApiOptions = computed(() => rawOptions(["responses", "chat_completions", "embeddings", "messages", "generate_content", "count_tokens", "openai_chat", "openai_embeddings", "rerank"]));
const upstreamProtocolOptions = computed(() => [
  ...protocolOptions.value,
  { value: "NULL", label: t("recordPage.filter.noUpstreamProtocol") },
  { value: "NOT_NULL", label: t("recordPage.filter.hasUpstreamProtocol") },
]);
const requestedNamespaceOptions = computed(() => rawOptions(["DIRECT", "LOGICAL", "UNKNOWN"]));
const requestedVariantOptions = computed(() => rawOptions(["BASE", "SUFFIX", "UNKNOWN"]));
const streamOptions = computed(() => rawOptions(["STREAMING", "NON_STREAMING", "UNKNOWN"]));
const stageOptions = computed(() => rawOptions(["receive", "authentication", "parse", "capability", "patch", "transform", "materialize", "governance", "connect", "upstream_response", "downstream_send"]));
const visibilityOptions = computed(() => rawOptions(["not_visible", "headers_committed", "body_started", "unknown"]));
const errorCodeOptions = computed(() => rawOptions(["authentication_error", "api_key_disabled_error", "api_key_expired_error", "invalid_request_error", "permission_error", "request_body_too_large_error", "unsupported_capability_error", "request_patch_conflict_error", "rate_limit_error", "concurrency_limit_error", "quota_exhausted_error", "client_cancelled_error", "server_error", "protocol_transform_error", "provider_configuration_error", "downstream_send_error", "upstream_invalid_request_error", "upstream_authentication_error", "upstream_rate_limit_error", "upstream_payload_too_large_error", "upstream_timeout_error", "upstream_service_error", "upstream_unexpected_status_error", "upstream_connect_error", "upstream_request_error", "upstream_response_error"]));
const transformOutcomeOptions = computed(() => transformOptions(TRANSFORM_DIAGNOSTIC_OUTCOMES));
const transformSegmentOptions = computed(() => transformOptions(TRANSFORM_SEGMENTS));
const transformIssueOutcomeOptions = computed(() => transformOptions(TRANSFORM_ISSUE_OUTCOMES));
const transformActionOptions = computed(() => transformOptions(TRANSFORM_ACTIONS));
const transformReasonCodeOptions = computed(() => transformOptions(TRANSFORM_REASON_CODES));
const transformFailureOriginOptions = computed(() => [
  ...transformOptions(TRANSFORM_FAILURE_ORIGINS, t("recordPage.filter.allFailureOrigins")),
  { value: "NULL", label: t("recordPage.filter.noFailureOrigin") },
  { value: "NOT_NULL", label: t("recordPage.filter.hasFailureOrigin") },
]);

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
        h(SelectTrigger, { class: "h-9 w-full" }, () => h(SelectValue)),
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
