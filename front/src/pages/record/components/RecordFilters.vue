<template>
  <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
    <div class="flex items-start justify-between gap-3 border-b border-gray-100 pb-4">
      <div>
        <h2 class="text-sm font-semibold text-gray-900">
          {{ t("recordPage.filter.title") }}
        </h2>
        <p class="mt-1 text-xs leading-5 text-gray-500">
          {{
            t(
              activeFilterCount
                ? "recordPage.filter.summaryActive"
                : "recordPage.filter.summaryAll",
              { count: activeFilterCount },
            )
          }}
        </p>
      </div>
      <Button
        variant="outline"
        size="sm"
        class="md:hidden"
        @click="$emit('togglePanel')"
      >
        <SlidersHorizontal class="mr-1.5 h-4 w-4" />
        {{
          t(
            panelOpen
              ? "recordPage.filter.hideFilters"
              : "recordPage.filter.showFilters",
          )
        }}
      </Button>
    </div>

    <div v-if="logicalIdentityFilterChips.length" class="mt-3 flex flex-wrap gap-2" :aria-label="t('recordPage.filter.appliedLogicalFilters')">
      <button
        v-for="chip in logicalIdentityFilterChips"
        :key="chip.key"
        type="button"
        class="rounded-full focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-gray-300"
        :aria-label="t('recordPage.filter.removeFilter', { label: chip.label })"
        @click="$emit('removeFilter', chip.key)"
      >
        <Badge variant="outline" class="gap-1 bg-gray-50 font-normal">
          <span class="text-gray-500">{{ chip.label }}:</span>
          <span class="font-mono text-gray-800">{{ chip.value }}</span>
          <span aria-hidden="true">×</span>
        </Badge>
      </button>
    </div>

    <div :class="['mt-4 space-y-4', panelOpen ? 'block' : 'hidden md:block']">
      <div class="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-6">
        <FilterInput
          :label="t('recordPage.filter.requestIdLabel')"
          :model-value="filters.request_id"
          mono
          @update:model-value="update('request_id', $event)"
        />
        <FilterInput
          :label="t('recordPage.filter.clientRequestIdLabel')"
          :model-value="filters.client_request_id"
          mono
          @update:model-value="update('client_request_id', $event)"
        />
        <FilterSelect
          :label="t('recordPage.filter.statusLabel')"
          :model-value="filters.status"
          :options="statusOptions"
          @update:model-value="update('status', $event)"
        />
        <FilterSelect
          :label="t('recordPage.filter.operationLabel')"
          :model-value="filters.operation"
          :options="operationOptions"
          @update:model-value="update('operation', $event)"
        />
        <FilterInput
          :label="t('recordPage.filter.providerIdLabel')"
          :model-value="filters.provider_id"
          inputmode="numeric"
          @update:model-value="update('provider_id', $event)"
        />
        <FilterSelect
          :label="t('recordPage.filter.downstreamProtocolLabel')"
          :model-value="filters.downstream_protocol"
          :options="protocolOptions"
          @update:model-value="update('downstream_protocol', $event)"
        />
      </div>

      <div class="border-t border-gray-100 pt-3">
        <button
          type="button"
          class="flex w-full items-center justify-between rounded-md py-2 text-left text-sm font-medium text-gray-700 hover:text-gray-950"
          @click="$emit('toggleAdvanced')"
        >
          <span class="flex items-center gap-2">
            {{ t("recordPage.filter.advancedFilters") }}
            <Badge v-if="advancedActiveFilterCount" variant="outline">
              {{ advancedActiveFilterCount }}
            </Badge>
          </span>
          <ChevronDown
            class="h-4 w-4 transition-transform"
            :class="advancedOpen && 'rotate-180'"
          />
        </button>

        <div
          v-if="advancedOpen"
          class="mt-3 grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-4"
        >
          <FilterInput
            :label="t('recordPage.filter.logicalModelIdLabel')"
            :model-value="filters.logical_model_id"
            inputmode="numeric"
            @update:model-value="update('logical_model_id', $event)"
          />
          <FilterSelect
            :label="t('recordPage.filter.requestedNamespaceLabel')"
            :model-value="filters.requested_model_namespace"
            :options="requestedNamespaceOptions"
            @update:model-value="update('requested_model_namespace', $event)"
          />
          <FilterSelect
            :label="t('recordPage.filter.requestedVariantLabel')"
            :model-value="filters.requested_model_variant"
            :options="requestedVariantOptions"
            @update:model-value="update('requested_model_variant', $event)"
          />
          <FilterInput
            :label="t('recordPage.filter.apiKeyIdLabel')"
            :model-value="filters.api_key_id"
            inputmode="numeric"
            @update:model-value="update('api_key_id', $event)"
          />
          <FilterInput
            :label="t('recordPage.filter.modelIdLabel')"
            :model-value="filters.model_id"
            inputmode="numeric"
            @update:model-value="update('model_id', $event)"
          />
          <FilterInput
            :label="t('recordPage.filter.sourceIdLabel')"
            :model-value="filters.source_id"
            inputmode="numeric"
            @update:model-value="update('source_id', $event)"
          />
          <FilterInput
            :label="t('recordPage.filter.providerKeyIdLabel')"
            :model-value="filters.provider_key_id"
            inputmode="numeric"
            @update:model-value="update('provider_key_id', $event)"
          />
          <FilterSelect
            :label="t('recordPage.filter.streamModeLabel')"
            :model-value="filters.stream_mode"
            :options="streamOptions"
            @update:model-value="update('stream_mode', $event)"
          />
          <FilterSelect
            :label="t('recordPage.filter.upstreamProtocolLabel')"
            :model-value="filters.upstream_protocol"
            :options="protocolOptions"
            @update:model-value="update('upstream_protocol', $event)"
          />
          <FilterSelect
            :label="t('recordPage.filter.terminalStageLabel')"
            :model-value="filters.terminal_stage"
            :options="stageOptions"
            @update:model-value="update('terminal_stage', $event)"
          />
          <FilterSelect
            :label="t('recordPage.filter.visibilityLabel')"
            :model-value="filters.visibility"
            :options="visibilityOptions"
            @update:model-value="update('visibility', $event)"
          />
          <FilterSelect
            :label="t('recordPage.filter.errorCodeLabel')"
            :model-value="filters.error_code"
            :options="errorCodeOptions"
            @update:model-value="update('error_code', $event)"
          />
          <FilterInput
            :label="t('recordPage.filter.receivedFromLabel')"
            :model-value="filters.received_at_from"
            type="datetime-local"
            @update:model-value="update('received_at_from', $event)"
          />
          <FilterInput
            :label="t('recordPage.filter.receivedToLabel')"
            :model-value="filters.received_at_to"
            type="datetime-local"
            @update:model-value="update('received_at_to', $event)"
          />
          <div class="hidden xl:block" />
          <FilterInput
            :label="t('recordPage.filter.durationMinLabel')"
            :model-value="filters.total_duration_ms_min"
            inputmode="numeric"
            suffix="ms"
            @update:model-value="update('total_duration_ms_min', $event)"
          />
          <FilterInput
            :label="t('recordPage.filter.durationMaxLabel')"
            :model-value="filters.total_duration_ms_max"
            inputmode="numeric"
            suffix="ms"
            @update:model-value="update('total_duration_ms_max', $event)"
          />
          <FilterInput
            :label="t('recordPage.filter.knownTokensMinLabel')"
            :model-value="filters.known_token_lower_bound_min"
            inputmode="numeric"
            @update:model-value="update('known_token_lower_bound_min', $event)"
          />
          <FilterInput
            :label="t('recordPage.filter.knownTokensMaxLabel')"
            :model-value="filters.known_token_lower_bound_max"
            inputmode="numeric"
            @update:model-value="update('known_token_lower_bound_max', $event)"
          />
        </div>
      </div>

      <div class="flex flex-col gap-2 border-t border-gray-100 pt-4 sm:flex-row sm:items-center sm:justify-between">
        <p class="text-xs leading-5 text-gray-500">
          {{ t("recordPage.filter.helpText") }}
        </p>
        <div class="flex gap-2">
          <Button variant="outline" :disabled="!activeFilterCount" @click="$emit('reset')">
            {{ t("recordPage.filter.resetButton") }}
          </Button>
          <Button @click="$emit('apply')">
            {{ t("recordPage.filter.applyButton") }}
          </Button>
        </div>
      </div>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, defineComponent, h } from "vue";
import { useI18n } from "vue-i18n";
import { ChevronDown, SlidersHorizontal } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { FilterOption, RecordFilters } from "../types";
import {
  DEFAULT_RECORD_FILTERS,
  RECORD_ADVANCED_FILTER_KEYS,
} from "../composables/useRecordQuery";

const props = defineProps<{
  filters: RecordFilters;
  appliedFilters: RecordFilters;
  panelOpen: boolean;
  advancedOpen: boolean;
}>();

const emit = defineEmits<{
  updateFilter: [key: keyof RecordFilters, value: string];
  togglePanel: [];
  toggleAdvanced: [];
  apply: [];
  reset: [];
  removeFilter: [key: keyof RecordFilters];
}>();

const { t } = useI18n();
const update = (key: keyof RecordFilters, value: string) =>
  emit("updateFilter", key, value);

const activeFilterCount = computed(
  () =>
    (Object.keys(DEFAULT_RECORD_FILTERS) as Array<keyof RecordFilters>).filter(
      (key) => props.filters[key] !== DEFAULT_RECORD_FILTERS[key],
    ).length,
);
const advancedActiveFilterCount = computed(
  () =>
    RECORD_ADVANCED_FILTER_KEYS.filter(
      (key) => props.filters[key] !== DEFAULT_RECORD_FILTERS[key],
    ).length,
);

const logicalIdentityFilterChips = computed(() =>
  ([
    ["logical_model_id", t("recordPage.filter.logicalModelIdLabel")],
    ["requested_model_namespace", t("recordPage.filter.requestedNamespaceLabel")],
    ["requested_model_variant", t("recordPage.filter.requestedVariantLabel")],
  ] as const)
    .filter(([key]) => props.appliedFilters[key] !== DEFAULT_RECORD_FILTERS[key])
    .map(([key, label]) => ({
      key,
      label,
      value: props.appliedFilters[key],
    })),
);

const all = (): FilterOption => ({ value: "ALL", label: t("recordPage.filter.all") });
const rawOptions = (values: string[]): FilterOption[] => [
  all(),
  ...values.map((value) => ({ value, label: value })),
];

const statusOptions = computed(() =>
  rawOptions(["SUCCESS", "ERROR", "CANCELLED"]),
);
const operationOptions = computed(() =>
  rawOptions(["GENERATION", "EMBEDDING", "RERANK", "COUNT_TOKENS", "MODELS_LIST"]),
);
const protocolOptions = computed(() =>
  rawOptions(["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"]),
);
const requestedNamespaceOptions = computed(() =>
  rawOptions(["DIRECT", "LOGICAL", "UNKNOWN"]),
);
const requestedVariantOptions = computed(() =>
  rawOptions(["BASE", "SUFFIX", "UNKNOWN"]),
);
const streamOptions = computed(() =>
  rawOptions(["STREAMING", "NON_STREAMING", "UNKNOWN"]),
);
const stageOptions = computed(() =>
  rawOptions([
    "receive",
    "authentication",
    "parse",
    "capability",
    "patch",
    "transform",
    "materialize",
    "governance",
    "connect",
    "upstream_response",
    "downstream_send",
  ]),
);
const visibilityOptions = computed(() =>
  rawOptions(["not_visible", "headers_committed", "body_started", "unknown"]),
);
const errorCodeOptions = computed(() => [
  all(),
  ...[
    "authentication_error",
    "api_key_disabled_error",
    "api_key_expired_error",
    "invalid_request_error",
    "permission_error",
    "request_body_too_large_error",
    "unsupported_capability_error",
    "request_patch_conflict_error",
    "rate_limit_error",
    "concurrency_limit_error",
    "quota_exhausted_error",
    "client_cancelled_error",
    "server_error",
    "protocol_transform_error",
    "provider_configuration_error",
    "downstream_send_error",
    "upstream_invalid_request_error",
    "upstream_authentication_error",
    "upstream_rate_limit_error",
    "upstream_payload_too_large_error",
    "upstream_timeout_error",
    "upstream_service_error",
    "upstream_unexpected_status_error",
    "upstream_connect_error",
    "upstream_request_error",
    "upstream_response_error",
  ].map((value) => ({ value, label: value })),
]);

const FilterSelect = defineComponent({
  props: {
    label: { type: String, required: true },
    modelValue: { type: String, required: true },
    options: { type: Array as () => FilterOption[], required: true },
  },
  emits: ["update:modelValue"],
  setup(childProps, { emit: childEmit }) {
    return () =>
      h("label", { class: "flex min-w-0 flex-col gap-1.5" }, [
        h(
          "span",
          { class: "text-xs font-medium uppercase tracking-wide text-gray-500" },
          childProps.label,
        ),
        h(
          Select,
          {
            modelValue: childProps.modelValue,
            "onUpdate:modelValue": (value: unknown) =>
              childEmit("update:modelValue", String(value)),
          },
          () => [
            h(SelectTrigger, { class: "w-full" }, () => h(SelectValue)),
            h(
              SelectContent,
              { bodyLock: false },
              () =>
                childProps.options.map((option) =>
                  h(SelectItem, { key: option.value, value: option.value }, () => option.label),
                ),
            ),
          ],
        ),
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
    return () =>
      h("label", { class: "flex min-w-0 flex-col gap-1.5" }, [
        h(
          "span",
          { class: "text-xs font-medium uppercase tracking-wide text-gray-500" },
          childProps.label,
        ),
        h("div", { class: "relative" }, [
          h(Input, {
            modelValue: childProps.modelValue,
            type: childProps.type,
            inputmode: childProps.inputmode,
            class: [
              "w-full",
              childProps.mono && "font-mono text-xs",
              childProps.suffix && "pr-14",
            ],
            "onUpdate:modelValue": (value: unknown) =>
              childEmit("update:modelValue", String(value)),
          }),
          childProps.suffix
            ? h(
                "span",
                {
                  class:
                    "pointer-events-none absolute inset-y-0 right-3 flex items-center text-[11px] text-gray-400",
                },
                childProps.suffix,
              )
            : null,
        ]),
      ]);
  },
});
</script>
