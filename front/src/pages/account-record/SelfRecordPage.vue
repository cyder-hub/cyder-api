<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import {
  ArrowDown,
  ArrowUp,
  Check,
  ChevronLeft,
  ChevronRight,
  ClipboardList,
  Copy,
  Layers,
} from "lucide-vue-next";
import { createInitialRead } from "@/services/initialRead";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { selfQueryReason } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";
import WalletPricingComponents from "./WalletPricingComponents.vue";
import SensitiveContentSummary from "@/components/sensitive-content/SensitiveContentSummary.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import SelfRecordOverview from "./SelfRecordOverview.vue";
import { sensitiveSummaryView } from "@/components/sensitive-content/summaryView";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import SelfRecordModelFilter from "./SelfRecordModelFilter.vue";
import SelfRecordDateTimeRangePicker from "./SelfRecordDateTimeRangePicker.vue";
import { useAppI18n } from "@/i18n";
import {
  accountVerificationState,
  onAccountScopeChange,
  onAccountVerificationChange,
} from "@/services/accountScope";
import {
  getSelfRecordDetail,
  listSelfRecordOptions,
  listSelfRecords,
} from "@/services/selfRecords";
import { beginPageMeasurement } from "@/services/performance";
import type {
  SelfRecordDetail,
  SelfRecordOption,
  SelfRecordPage,
  SelfRecordSummary,
} from "@/services/types/selfRecords";
import { formatTimestamp } from "@/utils/datetime";
import { copyText } from "@/utils/clipboard";
import { toastController } from "@/services/uiFeedback";
import {
  RECORD_OPERATIONS,
  RECORD_PROTOCOLS,
  RECORD_STATUSES,
  recordCacheText,
  recordDecimalText,
  recordDetailUnavailable,
  recordDisplayModelName,
  recordFiltersFromQuery,
  recordKeyText,
  recordModelSelection,
  recordOptionLabel,
  recordRequestIdFromQuery,
  recordRouteFiltersChanged,
  recordSecondsText,
  recordSpeedText,
  recordTimeBounds,
  recordTokenText,
  type SelfRecordFilters,
} from "./recordState";

function operationLabel(value: string): string {
  return RECORD_OPERATIONS.includes(value as (typeof RECORD_OPERATIONS)[number])
    ? t(`selfRecords.operationValue.${value as (typeof RECORD_OPERATIONS)[number]}`)
    : t("selfRecords.unknown");
}
function protocolLabel(value: string): string {
  return RECORD_PROTOCOLS.includes(value as (typeof RECORD_PROTOCOLS)[number])
    ? t(`selfRecords.protocolValue.${value as (typeof RECORD_PROTOCOLS)[number]}`)
    : t("selfRecords.unknown");
}

const { t, locale } = useAppI18n();
const route = useRoute();
const router = useRouter();
const filters = ref<SelfRecordFilters>(recordFiltersFromQuery(route.query));
const linkedModelLabel = computed(() =>
  typeof route.query.model_label === "string"
    ? route.query.model_label.slice(0, 200)
    : t("selfRecords.model"),
);
const linkedKeyLabel = computed(() =>
  typeof route.query.key_label === "string"
    ? route.query.key_label.slice(0, 200)
    : t("selfRecords.key"),
);
const cursors = ref<(string | null)[]>([null]);
const loadedPages = ref<SelfRecordPage[]>([]);
const page = ref(1);
const result = ref<SelfRecordPage | null>(null);
const loading = ref(true);
const error = ref(false);
const listReason = ref<SelfQueryReason>("UNAVAILABLE");
const options = ref<SelfRecordOption[]>([]);
const currentOptions = ref<SelfRecordOption[]>([]);
const selectedPhysical = ref<SelfRecordOption | null>(null);
const selectedLogical = ref<SelfRecordOption | null>(null);
const optionTotal = ref(0);
const optionSearch = ref("");
const optionError = ref(false);
const optionReason = ref<SelfQueryReason>("UNAVAILABLE");
const optionsLoading = ref(false);
const modelOpen = ref(false);
const draftFrom = ref(
  filters.value.received_at_from === undefined ? "" : localInput(filters.value.received_at_from),
);
const draftTo = ref(
  filters.value.received_at_to === undefined ? "" : localInput(filters.value.received_at_to),
);
const timeError = ref(false);
const detailOrigin = ref<HTMLElement | null>(null);
let openedFromList = false;
const selectedId = ref(recordRequestIdFromQuery(route.query));
const detail = ref<SelfRecordDetail | null>(null);
const detailLoading = ref(false);
const detailError = ref(false);
const detailReason = ref<SelfQueryReason>("UNAVAILABLE");
const detailUnavailable = ref(false);
const copiedRequestId = ref<string | null>(null);
let copyTimer: ReturnType<typeof setTimeout> | null = null;
let listRequest: AbortController | null = null;
let readSignature = "";
let optionRequest: AbortController | null = null;
let detailRequest: AbortController | null = null;

function visibleOptions(
  kind: SelfRecordOption["kind"],
  selected: SelfRecordOption | null,
): SelfRecordOption[] {
  const byId = new Map<string, SelfRecordOption>();
  for (const item of [...currentOptions.value, ...options.value])
    if (item.kind === kind && !byId.has(item.id)) byId.set(item.id, item);
  if (selected && !byId.has(selected.id)) byId.set(selected.id, selected);
  return [...byId.values()];
}
const physicalOptions = computed(() => visibleOptions("PHYSICAL", selectedPhysical.value));
const logicalOptions = computed(() => visibleOptions("LOGICAL", selectedLogical.value));
const modelOptions = computed(() => [...physicalOptions.value, ...logicalOptions.value]);
const modelLabel = computed(() => {
  const names = [
    filters.value.model_id === undefined
      ? null
      : physicalOptions.value.find((option) => option.id === String(filters.value.model_id)),
    filters.value.logical_model_id === undefined
      ? null
      : logicalOptions.value.find((option) => option.id === String(filters.value.logical_model_id)),
  ];
  return (
    names
      .map((option, index) =>
        option
          ? recordOptionLabel(option)
          : (index === 0 ? filters.value.model_id : filters.value.logical_model_id) !== undefined
            ? linkedModelLabel.value
            : "",
      )
      .filter(Boolean)
      .join(" · ") || t("selfRecords.all")
  );
});
const hasModelFilter = computed(
  () => filters.value.model_id !== undefined || filters.value.logical_model_id !== undefined,
);
const hasFilters = computed(() =>
  Object.values(filters.value).some((value) => value !== undefined),
);
const hasMoreOptions = computed(() => options.value.length < optionTotal.value);
const listCurrency = computed(
  () => result.value?.items.find((record) => record.consumption.currency)?.consumption.currency,
);
const hasSensitiveMatches = computed(() => {
  const view = sensitiveSummaryView(detail.value?.sensitive_content);
  return (
    view.state === "PRESENT" &&
    (view.candidates > 0 ||
      view.replacements > 0 ||
      view.mappings > 0 ||
      view.restorations > 0 ||
      view.rules.some((rule) => rule.candidates > 0 || rule.replacements > 0))
  );
});

async function load(): Promise<void> {
  if (accountVerificationState().pending) return;
  const signature = JSON.stringify([filters.value, cursors.value[page.value - 1], page.value]);
  if (listRequest && readSignature === signature) return;
  listRequest?.abort();
  const current = new AbortController();
  listRequest = current;
  readSignature = signature;
  loading.value = true;
  error.value = false;
  listReason.value = "UNAVAILABLE";
  const measurement = beginPageMeasurement("RECORDS");
  let outcome: "SUCCESS" | "FAILURE" | "CANCELLED" = "CANCELLED";
  try {
    const data = await listSelfRecords(
      filters.value,
      cursors.value[page.value - 1] ?? null,
      current.signal,
      measurement?.parent_id,
    );
    if (current.signal.aborted || listRequest !== current) return;
    measurement?.ready();
    result.value = data;
    loadedPages.value[page.value - 1] = data;
    cursors.value[page.value] = data.next_cursor;
    outcome = "SUCCESS";
  } catch (failure) {
    if (!current.signal.aborted && listRequest === current) {
      outcome = "FAILURE";
      error.value = true;
      listReason.value = selfQueryReason(failure);
    }
  } finally {
    if (listRequest === current) {
      loading.value = false;
      listRequest = null;
    }
    measurement?.finish(outcome);
  }
}

async function loadOptions(reset: boolean): Promise<void> {
  optionRequest?.abort();
  const current = new AbortController();
  optionRequest = current;
  optionsLoading.value = true;
  optionError.value = false;
  optionReason.value = "UNAVAILABLE";
  const offset = reset ? 0 : options.value.length;
  try {
    const data = await listSelfRecordOptions(optionSearch.value.trim(), offset, current.signal);
    if (current.signal.aborted || optionRequest !== current) return;
    currentOptions.value = data.current_items;
    options.value = reset ? data.items : [...options.value, ...data.items];
    optionTotal.value = data.total;
  } catch (failure) {
    if (!current.signal.aborted && optionRequest === current) {
      optionError.value = true;
      optionReason.value = selfQueryReason(failure);
    }
  } finally {
    if (optionRequest === current) {
      optionsLoading.value = false;
      optionRequest = null;
    }
  }
}

function changeFilters(next: SelfRecordFilters): void {
  filters.value = next;
  page.value = 1;
  cursors.value = [null];
  loadedPages.value = [];
  void load();
}
function chooseModel(option: SelfRecordOption | null): void {
  selectedPhysical.value = option?.kind === "PHYSICAL" ? option : null;
  selectedLogical.value = option?.kind === "LOGICAL" ? option : null;
  modelOpen.value = false;
  changeFilters(recordModelSelection(filters.value, option));
}
function chooseStatus(value: string): void {
  changeFilters({
    ...filters.value,
    status: value === "ALL" ? undefined : (value as SelfRecordFilters["status"]),
  });
}
function chooseOperation(value: string): void {
  changeFilters({
    ...filters.value,
    operation: value === "ALL" ? undefined : (value as SelfRecordFilters["operation"]),
  });
}
function chooseProtocol(value: string): void {
  changeFilters({
    ...filters.value,
    downstream_protocol:
      value === "ALL" ? undefined : (value as SelfRecordFilters["downstream_protocol"]),
  });
}
function localInput(timestamp: number): string {
  const value = new Date(timestamp - new Date(timestamp).getTimezoneOffset() * 60_000);
  return value.toISOString().slice(0, 23);
}
function chooseTimeBound(bound: "from" | "to", value: string): void {
  chooseTimeRange(bound === "from" ? value : draftFrom.value, bound === "to" ? value : draftTo.value);
}
function chooseTimeRange(from: string, to: string): void {
  draftFrom.value = from;
  draftTo.value = to;
  const complete = [draftFrom.value, draftTo.value].every(
    (draft) => !draft || /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,3})?$/.test(draft),
  );
  if (!complete) {
    timeError.value = false;
    return;
  }
  const bounds = recordTimeBounds(draftFrom.value, draftTo.value);
  if (!bounds) {
    timeError.value = true;
    return;
  }
  timeError.value = false;
  if (
    bounds.received_at_from !== filters.value.received_at_from ||
    bounds.received_at_to !== filters.value.received_at_to
  ) {
    changeFilters({ ...filters.value, ...bounds });
  }
}
defineExpose({ chooseTimeBound, chooseTimeRange });
function reset(): void {
  modelOpen.value = false;
  optionSearch.value = "";
  selectedPhysical.value = null;
  selectedLogical.value = null;
  draftFrom.value = "";
  draftTo.value = "";
  timeError.value = false;
  changeFilters({});
  void loadOptions(true);
}
function go(next: number): void {
  if (
    next < 1 ||
    (next > page.value && !result.value?.next_cursor) ||
    (next < page.value && cursors.value[next - 1] === undefined)
  )
    return;
  page.value = next;
  if (loadedPages.value[next - 1]) {
    listRequest?.abort();
    result.value = loadedPages.value[next - 1];
    loading.value = false;
    error.value = false;
    listReason.value = "UNAVAILABLE";
  } else {
    void load();
  }
}
async function openDetail(record: SelfRecordSummary, event?: MouseEvent): Promise<void> {
  detailOrigin.value = (event?.currentTarget as HTMLElement | null) ?? null;
  openedFromList = true;
  await router.push({ query: { ...route.query, request_id: record.request_id } });
}
async function loadDetail(): Promise<void> {
  if (!selectedId.value) return;
  detailRequest?.abort();
  const current = new AbortController();
  detailRequest = current;
  detail.value = null;
  detailLoading.value = true;
  detailError.value = false;
  detailReason.value = "UNAVAILABLE";
  detailUnavailable.value = false;
  try {
    const data = await getSelfRecordDetail(selectedId.value, current.signal);
    if (!current.signal.aborted && detailRequest === current) detail.value = data;
  } catch (error) {
    if (!current.signal.aborted && detailRequest === current) {
      detailUnavailable.value = recordDetailUnavailable(error);
      detailError.value = !detailUnavailable.value;
      detailReason.value = selfQueryReason(error);
    }
  } finally {
    if (detailRequest === current) {
      detailLoading.value = false;
      detailRequest = null;
    }
  }
}
async function copyRequestId(id: string): Promise<void> {
  if (await copyText(id)) {
    copiedRequestId.value = id;
    if (copyTimer !== null) clearTimeout(copyTimer);
    copyTimer = setTimeout(() => {
      if (copiedRequestId.value === id) copiedRequestId.value = null;
      copyTimer = null;
    }, 1500);
    toastController.success(t("selfRecords.requestIdCopied"));
  } else {
    toastController.error(t("selfRecords.copyFailed"));
  }
}
function restoreDetailFocus(event: Event): void {
  event.preventDefault();
  detailOrigin.value?.focus({ preventScroll: true });
}
function closeDetail(): void {
  detailRequest?.abort();
  selectedId.value = "";
  detail.value = null;
  detailUnavailable.value = false;
  copiedRequestId.value = null;
}
function dismissDetail(): void {
  if (!selectedId.value) return;
  // Close immediately so repeated overlay events cannot navigate back twice.
  closeDetail();
  if (openedFromList) router.back();
  else void router.replace({ query: { ...route.query, request_id: undefined } });
}
function clearScope(): void {
  listRequest?.abort();
  optionRequest?.abort();
  closeDetail();
  if (copyTimer !== null) {
    clearTimeout(copyTimer);
    copyTimer = null;
  }
  filters.value = {};
  cursors.value = [null];
  loadedPages.value = [];
  page.value = 1;
  result.value = null;
  options.value = [];
  currentOptions.value = [];
  optionTotal.value = 0;
  error.value = false;
  optionError.value = false;
  detailError.value = false;
  listReason.value = "UNAVAILABLE";
  optionReason.value = "UNAVAILABLE";
  detailReason.value = "UNAVAILABLE";
  selectedPhysical.value = null;
  selectedLogical.value = null;
  modelOpen.value = false;
  optionSearch.value = "";
  openedFromList = false;
  detailOrigin.value = null;
  draftFrom.value = "";
  draftTo.value = "";
  timeError.value = false;
}
const stopScope = onAccountScopeChange(clearScope);
const initialRead = createInitialRead(
  () => {
    void load();
    void loadOptions(true);
    if (selectedId.value) void loadDetail();
  },
  () => accountVerificationState().pending,
);
const stopVerification = onAccountVerificationChange((state) => {
  if (state.pending) {
    listRequest?.abort();
    listRequest = null;
    optionRequest?.abort();
    optionRequest = null;
    loading.value = false;
    optionsLoading.value = false;
    closeDetail();
    modelOpen.value = false;
  } else {
    initialRead();
  }
});
watch(
  () => route.query,
  (query, previous) => {
    closeDetail();
    if (recordRouteFiltersChanged(query, previous)) {
      changeFilters(recordFiltersFromQuery(query));
      draftFrom.value =
        filters.value.received_at_from === undefined
          ? ""
          : localInput(filters.value.received_at_from);
      draftTo.value =
        filters.value.received_at_to === undefined ? "" : localInput(filters.value.received_at_to);
    }
    selectedId.value = recordRequestIdFromQuery(query);
    if (selectedId.value) void loadDetail();
    else openedFromList = false;
  },
);
onMounted(initialRead);
onBeforeUnmount(() => {
  stopScope();
  stopVerification();
  clearScope();
});

function hasKnownTokens(record: SelfRecordSummary): boolean {
  return record.usage.known_input_tokens !== null || record.usage.known_output_tokens !== null;
}
function inputTokenText(record: SelfRecordSummary): string {
  return record.usage.known_input_tokens === null
    ? "?"
    : (recordTokenText(record.usage.known_input_tokens, locale.value) ?? "?");
}
function outputTokenText(record: SelfRecordSummary): string {
  return record.usage.known_output_tokens === null
    ? "?"
    : (recordTokenText(record.usage.known_output_tokens, locale.value) ?? "?");
}
function cacheRateText(record: SelfRecordSummary): string | null {
  return recordCacheText(record.usage);
}
function usage(record: SelfRecordSummary): string {
  const quantities = hasKnownTokens(record)
    ? `${inputTokenText(record)} / ${outputTokenText(record)}`
    : t("selfRecords.unknown");
  return `${quantities} · ${cacheRateText(record) ?? "/"}`;
}
function statusPillClass(status: SelfRecordSummary["status"]): string {
  if (status === "SUCCESS") return "bg-emerald-50/90 text-emerald-700";
  if (status === "ERROR") return "bg-red-50/90 text-red-700";
  return "bg-gray-100 text-gray-600";
}
function statusDotClass(status: SelfRecordSummary["status"]): string {
  if (status === "SUCCESS") return "bg-emerald-500";
  if (status === "ERROR") return "bg-red-500";
  return "bg-gray-400";
}
function debitAmount(record: SelfRecordSummary): string {
  return (
    recordDecimalText(record.consumption.amount) ??
    t(`selfRecords.consumption.${record.consumption.state}`)
  );
}
function debitSettlementNote(record: SelfRecordSummary): string | null {
  const status = record.consumption.settlement_status;
  return status === "PARTIALLY_SETTLED" || status === "UNSETTLED"
    ? t(`recordMoneyLabels.status.${status}`)
    : null;
}

type OverviewMetric = { key: string; label: string; value: string; unit?: string };
const overviewMetrics = computed<OverviewMetric[]>(() => {
  const record = detail.value?.summary;
  if (!record) return [];
  const metrics: OverviewMetric[] = [
    {
      key: "tps",
      label: t("selfRecords.tps"),
      unit: "tok/s",
      value: recordSpeedText(record) ?? "/",
    },
    {
      key: "duration",
      label: t("selfRecords.totalDuration"),
      unit: "s",
      value: recordSecondsText(record.total_duration_ms) ?? "/",
    },
  ];
  if (record.actual_response_mode === "STREAMING" && record.first_token_after_ms !== null) {
    metrics.push({
      key: "ttft",
      label: t("selfRecords.ttft"),
      unit: "s",
      value: recordSecondsText(record.first_token_after_ms) ?? "/",
    });
  }
  for (const [key, label, quantity] of [
    ["input", t("selfRecords.input"), record.usage.known_input_tokens],
    ["output", t("selfRecords.output"), record.usage.known_output_tokens],
  ] as const) {
    metrics.push({
      key,
      label,
      value: recordTokenText(quantity, locale.value) ?? "/",
    });
  }
  metrics.push({
    key: "cache",
    label: t("selfRecords.cacheRate"),
    value: recordCacheText(record.usage) ?? "/",
  });
  return metrics;
});
</script>

<template>
  <div
    class="app-page flex min-h-0 flex-1 flex-col overflow-hidden [@media(max-height:600px)]:overflow-y-auto"
    data-self-records-scroll
  >
    <div
      class="app-page-shell min-h-0 flex-1 [@media(max-height:600px)]:min-h-[36rem]"
      data-self-records
    >
      <div class="flex min-h-0 flex-1 flex-col gap-3.5" data-self-records-list>
        <!-- Flat Inline Filter Toolbar (all 6 filters directly visible, uniform h-9) -->
        <div class="shrink-0 border-b border-gray-100 pb-3.5" data-self-record-filters>
          <div class="flex flex-wrap items-center gap-1.5 sm:gap-2">
            <SelfRecordModelFilter
              v-model:open="modelOpen"
              v-model:search="optionSearch"
              :prefix="t('selfRecords.model')"
              :active="hasModelFilter"
              :label="modelLabel"
              :options="modelOptions"
              :model-id="filters.model_id"
              :logical-model-id="filters.logical_model_id"
              :loading="optionsLoading"
              :has-more="hasMoreOptions"
              class="h-9 min-h-0 sm:h-9 sm:min-h-0 w-full shadow-none sm:w-44"
              @select="chooseModel"
              @search="loadOptions(true)"
              @more="loadOptions(false)"
            >
              <SelfErrorNotice
                v-if="optionError"
                context="query"
                :reason="optionReason"
                :title="t('selfRecords.optionsFailed')"
                retry-read
                @retry="loadOptions(true)"
              />
            </SelfRecordModelFilter>

            <Select
              :model-value="filters.status ?? 'ALL'"
              @update:model-value="chooseStatus(String($event))"
            >
              <SelectTrigger
                id="self-record-status"
                class="h-9 min-h-0 sm:h-9 sm:min-h-0 w-auto gap-1.5 rounded-md border-gray-200 px-2.5 text-xs shadow-none transition-colors hover:bg-gray-50"
                :class="filters.status ? 'border-gray-300 bg-gray-50/80 text-gray-900' : 'bg-white text-gray-700'"
                data-self-record-status
                :aria-label="t('selfRecords.status')"
              >
                <span class="shrink-0 text-gray-400">{{ t("selfRecords.status") }}</span>
                <span class="truncate" :class="filters.status && 'font-medium text-gray-900'">
                  <SelectValue />
                </span>
              </SelectTrigger>
              <SelectContent class="rounded-lg border-gray-200/90 bg-white shadow-sm">
                <SelectGroup>
                  <SelectItem value="ALL">{{ t("selfRecords.all") }}</SelectItem>
                  <SelectItem v-for="value in RECORD_STATUSES" :key="value" :value="value">
                    {{ t(`selfRecords.statusValue.${value}`) }}
                  </SelectItem>
                </SelectGroup>
              </SelectContent>
            </Select>

            <Select
              :model-value="filters.operation ?? 'ALL'"
              @update:model-value="chooseOperation(String($event))"
            >
              <SelectTrigger
                id="self-record-operation"
                class="h-9 min-h-0 sm:h-9 sm:min-h-0 w-auto gap-1.5 rounded-md border-gray-200 px-2.5 text-xs shadow-none transition-colors hover:bg-gray-50"
                :class="filters.operation ? 'border-gray-300 bg-gray-50/80 text-gray-900' : 'bg-white text-gray-700'"
                data-self-record-operation
                :aria-label="t('selfRecords.operation')"
              >
                <span class="shrink-0 text-gray-400">{{ t("selfRecords.operation") }}</span>
                <span class="truncate" :class="filters.operation && 'font-medium text-gray-900'">
                  <SelectValue />
                </span>
              </SelectTrigger>
              <SelectContent class="rounded-lg border-gray-200/90 bg-white shadow-sm">
                <SelectGroup>
                  <SelectItem value="ALL">{{ t("selfRecords.all") }}</SelectItem>
                  <SelectItem v-for="value in RECORD_OPERATIONS" :key="value" :value="value">
                    {{ t(`selfRecords.operationValue.${value}`) }}
                  </SelectItem>
                </SelectGroup>
              </SelectContent>
            </Select>

            <Select
              :model-value="filters.downstream_protocol ?? 'ALL'"
              @update:model-value="chooseProtocol(String($event))"
            >
              <SelectTrigger
                id="self-record-protocol"
                class="h-9 min-h-0 sm:h-9 sm:min-h-0 w-auto gap-1.5 rounded-md border-gray-200 px-2.5 text-xs shadow-none transition-colors hover:bg-gray-50"
                :class="
                  filters.downstream_protocol
                    ? 'border-gray-300 bg-gray-50/80 text-gray-900'
                    : 'bg-white text-gray-700'
                "
                data-self-record-protocol
                :aria-label="t('selfRecords.protocol')"
              >
                <span class="shrink-0 text-gray-400">{{ t("selfRecords.protocol") }}</span>
                <span
                  class="truncate"
                  :class="filters.downstream_protocol && 'font-medium text-gray-900'"
                >
                  <SelectValue />
                </span>
              </SelectTrigger>
              <SelectContent class="rounded-lg border-gray-200/90 bg-white shadow-sm">
                <SelectGroup>
                  <SelectItem value="ALL">{{ t("selfRecords.all") }}</SelectItem>
                  <SelectItem v-for="value in RECORD_PROTOCOLS" :key="value" :value="value">
                    {{ t(`selfRecords.protocolValue.${value}`) }}
                  </SelectItem>
                </SelectGroup>
              </SelectContent>
            </Select>

            <SelfRecordDateTimeRangePicker
              :from="draftFrom"
              :to="draftTo"
              :invalid="timeError"
              class="min-w-[13.5rem] flex-1 sm:min-w-0 sm:flex-none sm:w-auto sm:max-w-[20rem]"
              @apply="chooseTimeRange"
            />

            <Button
              type="button"
              variant="ghost"
              size="sm"
              class="h-9 min-h-0 sm:h-9 sm:min-h-0 shrink-0 px-2 text-xs text-gray-500 hover:bg-gray-100 hover:text-gray-900 disabled:text-gray-300 sm:ml-auto"
              :disabled="!hasFilters && !draftFrom && !draftTo"
              data-self-record-reset
              @click="reset"
            >
              {{ t("selfRecords.reset") }}
            </Button>
          </div>

          <p v-if="timeError" role="alert" class="mt-2 text-xs text-red-600">
            {{ t("selfRecords.invalidTime") }}
          </p>
          <div
            v-if="filters.api_key_id"
            class="mt-2 inline-flex items-center gap-1.5 rounded-md border border-gray-200/80 bg-gray-50/80 px-2.5 py-1 text-xs text-gray-600"
            data-statistics-record-filters
          >
            <span class="text-gray-400">{{ t("selfRecords.key") }}:</span>
            <span class="font-medium text-gray-800">{{ linkedKeyLabel }}</span>
          </div>
        </div>

        <!-- Main Records Area -->
        <div class="min-h-0 flex-1 overflow-hidden" data-self-record-table-area>
          <SelfErrorNotice
            v-if="error"
            context="query"
            :reason="listReason"
            :title="t('selfRecords.loadFailed')"
            retry-read
            @retry="load"
          />

          <!-- Zero-Jump Loading Skeletons (initial load only) -->
          <template v-else-if="loading && !result">
            <span role="status" class="sr-only">{{ t("common.loading") }}</span>
            <div class="h-full space-y-2.5 overflow-y-auto pb-2 md:hidden">
              <div
                v-for="index in 6"
                :key="index"
                class="flex flex-col gap-2.5 rounded-xl border border-gray-200/80 bg-white p-3.5"
              >
                <div class="flex items-center justify-between gap-2">
                  <Skeleton class="h-3.5 w-32" />
                  <Skeleton class="h-5 w-12 rounded-full" />
                </div>
                <div class="flex items-center justify-between gap-2">
                  <Skeleton class="h-4 w-40" />
                  <Skeleton class="h-4 w-14" />
                </div>
                <Skeleton class="h-9 w-full rounded-lg" />
                <div class="flex items-center justify-between gap-2">
                  <Skeleton class="h-3.5 w-36" />
                  <Skeleton class="h-3.5 w-24" />
                </div>
              </div>
            </div>

            <Table
              scroll
              class="w-full"
              container-class="hidden rounded-lg border border-gray-200 bg-white md:block"
            >
              <TableHeader sticky>
                <TableRow class="bg-gray-50/90 hover:bg-gray-50/90">
                  <TableHead class="text-xs font-medium text-gray-500">{{ t("selfRecords.provider") }}</TableHead>
                  <TableHead class="text-xs font-medium text-gray-500">{{ t("selfRecords.model") }}</TableHead>
                  <TableHead class="text-xs font-medium text-gray-500">{{ t("selfRecords.apiKey") }}</TableHead>
                  <TableHead class="text-xs font-medium text-gray-500">{{ t("selfRecords.status") }}</TableHead>
                  <TableHead class="text-xs font-medium text-gray-500">{{ t("selfRecords.inputOutputCache") }}</TableHead>
                  <TableHead class="text-xs font-medium text-gray-500">{{ t("selfRecords.performance") }}</TableHead>
                  <TableHead class="text-right text-xs font-medium text-gray-500">{{ t("selfRecords.debit") }}</TableHead>
                  <TableHead class="text-right text-xs font-medium text-gray-500">{{ t("selfRecords.time") }}</TableHead>
                  <TableHead class="w-10" />
                </TableRow>
              </TableHeader>
              <TableBody>
                <TableRow v-for="index in 10" :key="index">
                  <TableCell><Skeleton class="h-4 w-24" /></TableCell>
                  <TableCell>
                    <Skeleton class="h-4 w-36" />
                    <Skeleton class="mt-1.5 h-3 w-24" />
                  </TableCell>
                  <TableCell>
                    <Skeleton class="h-4 w-24" />
                    <Skeleton class="mt-1.5 h-3 w-28" />
                  </TableCell>
                  <TableCell><Skeleton class="h-5 w-12 rounded-full" /></TableCell>
                  <TableCell>
                    <Skeleton class="h-4 w-28" />
                    <Skeleton class="mt-1.5 h-3 w-12" />
                  </TableCell>
                  <TableCell>
                    <Skeleton class="h-4 w-14" />
                    <Skeleton class="mt-1.5 h-3 w-16" />
                  </TableCell>
                  <TableCell class="text-right"><Skeleton class="ml-auto h-4 w-14" /></TableCell>
                  <TableCell class="text-right"><Skeleton class="ml-auto h-3.5 w-28" /></TableCell>
                  <TableCell class="text-right"><Skeleton class="ml-auto size-6 rounded-md" /></TableCell>
                </TableRow>
              </TableBody>
            </Table>
          </template>

          <!-- Empty State -->
          <div
            v-else-if="result?.total === 0"
            class="flex flex-col items-center justify-center rounded-xl border border-gray-100 bg-gray-50/50 py-16 text-center"
          >
            <ClipboardList class="h-9 w-9 stroke-1 text-gray-300" aria-hidden="true" />
            <p class="mt-2.5 text-sm font-medium text-gray-500">{{ t("selfRecords.empty") }}</p>
          </div>

          <template v-else-if="result">
            <span v-if="loading" role="status" class="sr-only">{{ t("common.loading") }}</span>
            <!-- Mobile Card List -->
            <div
              class="h-full space-y-2.5 overflow-y-auto overscroll-contain pb-2 transition-opacity duration-150 md:hidden"
              :class="loading && 'pointer-events-none opacity-60'"
              data-self-record-mobile-list
            >
              <article
                v-for="record in result.items"
                :key="record.request_id"
                :data-self-record-id="record.request_id"
                class="flex cursor-pointer flex-col gap-2.5 rounded-xl border border-gray-200/80 bg-white p-3.5 text-xs transition-colors active:bg-gray-50"
                @click="openDetail(record, $event)"
              >
                <div class="flex items-center justify-between gap-2">
                  <div class="flex min-w-0 items-center gap-1.5 text-[11px] text-gray-400">
                    <span class="max-w-[48%] shrink-0 truncate font-medium text-gray-500">
                      {{ record.provider_name ?? "/" }}
                    </span>
                    <span class="shrink-0 text-gray-300" aria-hidden="true">·</span>
                    <span class="min-w-0 truncate">
                      {{ operationLabel(record.operation) }} · {{ protocolLabel(record.downstream_protocol) }}
                    </span>
                  </div>
                  <Badge
                    variant="secondary"
                    class="inline-flex shrink-0 items-center gap-1.5 rounded-full border-0 px-2 py-0 text-[11px] leading-5 font-medium"
                    :class="statusPillClass(record.status)"
                  >
                    <span class="size-1.5 rounded-full" :class="statusDotClass(record.status)" aria-hidden="true" />
                    <span>{{ t(`selfRecords.statusValue.${record.status}`) }}</span>
                  </Badge>
                </div>

                <div class="flex items-baseline justify-between gap-3">
                  <p
                    class="min-w-0 truncate text-sm font-semibold text-gray-900"
                    :class="record.logical_model_name && 'text-sky-700'"
                  >
                    {{ recordDisplayModelName(record) }}
                  </p>
                  <div class="shrink-0 text-right">
                    <span class="text-sm font-semibold text-gray-900 tabular-nums">
                      {{ debitAmount(record) }}
                    </span>
                    <span
                      v-if="debitSettlementNote(record)"
                      class="ml-1 text-[11px] font-medium text-amber-700"
                    >
                      {{ debitSettlementNote(record) }}
                    </span>
                  </div>
                </div>

                <div class="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 rounded-lg bg-gray-50/90 px-2.5 py-2 text-[11px] tabular-nums">
                  <div class="flex flex-wrap items-center gap-2.5">
                    <template v-if="hasKnownTokens(record)">
                      <span class="inline-flex items-center gap-1 text-gray-700" :aria-label="`${t('selfRecords.input')}: ${inputTokenText(record)}`">
                        <ArrowUp class="size-3 shrink-0 text-gray-400" aria-hidden="true" />
                        <span>{{ inputTokenText(record) }}</span>
                      </span>
                      <span class="inline-flex items-center gap-1 text-gray-700" :aria-label="`${t('selfRecords.output')}: ${outputTokenText(record)}`">
                        <ArrowDown class="size-3 shrink-0 text-gray-400" aria-hidden="true" />
                        <span>{{ outputTokenText(record) }}</span>
                      </span>
                      <span
                        v-if="cacheRateText(record)"
                        class="inline-flex items-center gap-1"
                        :class="cacheRateText(record) === '0%' ? 'text-gray-400' : 'text-emerald-700'"
                        :aria-label="`${t('selfRecords.cacheRate')}: ${cacheRateText(record)}`"
                      >
                        <Layers class="size-3 shrink-0" aria-hidden="true" />
                        <span>{{ cacheRateText(record) }}</span>
                      </span>
                    </template>
                    <span v-else class="text-gray-400">{{ t("selfRecords.unknown") }}</span>
                  </div>
                  <div class="flex items-center gap-2 text-gray-500">
                    <span>{{ recordSecondsText(record.total_duration_ms) ? `${recordSecondsText(record.total_duration_ms)}s` : "/" }}</span>
                    <span class="text-gray-300" aria-hidden="true">·</span>
                    <span>{{ recordSpeedText(record) ? `${recordSpeedText(record)} tok/s` : "/" }}</span>
                  </div>
                </div>

                <div class="flex items-center justify-between gap-2 pt-0.5">
                  <div class="min-w-0 space-y-0.5">
                    <p
                      class="flex min-w-0 items-baseline gap-1 whitespace-nowrap text-[11px]"
                      :aria-label="recordKeyText(record)"
                    >
                      <span class="min-w-0 truncate font-medium text-gray-600">{{ record.key_name }}</span>
                      <span class="shrink-0 font-mono text-gray-400"> {{ record.key_mask }}</span>
                    </p>
                    <p class="font-mono text-[11px] text-gray-400 tabular-nums">
                      {{ formatTimestamp(record.received_at, locale) }}
                    </p>
                  </div>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    class="size-7 min-h-0 shrink-0 rounded-md text-gray-400 hover:bg-gray-100 hover:text-gray-900"
                    :aria-label="t('common.details')"
                    data-self-record-item
                    :data-self-record-detail="record.request_id"
                    @click.stop="openDetail(record, $event)"
                  >
                    <ChevronRight class="size-4" />
                  </Button>
                </div>
              </article>
            </div>

            <!-- Desktop Holistic Table (Provider & Model separated, icon-prefixed I/O, clickable rows) -->
            <Table
              scroll
              class="w-full"
              :container-class="[
                'hidden rounded-lg border border-gray-200 bg-white transition-opacity duration-150 md:block',
                loading && 'pointer-events-none opacity-60',
              ]"
              data-self-record-table
            >
              <TableHeader sticky>
                <TableRow class="bg-gray-50/95 hover:bg-gray-50/95">
                  <TableHead class="min-w-[6.5rem] text-xs font-medium text-gray-500">
                    {{ t("selfRecords.provider") }}
                  </TableHead>
                  <TableHead class="min-w-[11rem] text-xs font-medium text-gray-500">
                    {{ t("selfRecords.model") }}
                  </TableHead>
                  <TableHead class="min-w-[8.5rem] text-xs font-medium text-gray-500">
                    {{ t("selfRecords.apiKey") }}
                  </TableHead>
                  <TableHead class="w-[5.5rem] text-xs font-medium text-gray-500">
                    {{ t("selfRecords.status") }}
                  </TableHead>
                  <TableHead class="min-w-[9.5rem] text-xs font-medium text-gray-500">
                    {{ t("selfRecords.inputOutputCache") }}
                  </TableHead>
                  <TableHead class="min-w-[6.75rem] text-xs font-medium text-gray-500">
                    {{ t("selfRecords.performance") }}
                  </TableHead>
                  <TableHead class="min-w-[6.25rem] text-right text-xs font-medium text-gray-500">
                    {{ t("selfRecords.debit") }}<span v-if="listCurrency" class="ml-1 font-normal text-gray-400">({{ listCurrency }})</span>
                  </TableHead>
                  <TableHead class="min-w-[9.25rem] text-right text-xs font-medium text-gray-500">
                    {{ t("selfRecords.time") }}
                  </TableHead>
                  <TableHead class="w-10 text-right">
                    <span class="sr-only">{{ t("common.actions") }}</span>
                  </TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                <TableRow
                  v-for="record in result.items"
                  :key="record.request_id"
                  :data-self-record-id="record.request_id"
                  class="group cursor-pointer transition-colors hover:bg-gray-50/80"
                  @click="openDetail(record, $event)"
                >
                  <!-- 1. Provider / Channel -->
                  <TableCell class="max-w-36 align-middle">
                    <Tooltip v-if="record.provider_name" :delay-duration="250">
                      <TooltipTrigger as-child>
                        <span class="block truncate text-xs font-medium text-gray-700">
                          {{ record.provider_name }}
                        </span>
                      </TooltipTrigger>
                      <TooltipContent class="rounded-md bg-gray-900 px-2.5 py-1.5 text-xs text-white shadow-sm">
                        {{ record.provider_name }}
                      </TooltipContent>
                    </Tooltip>
                    <span v-else class="text-xs text-gray-300">/</span>
                  </TableCell>

                  <!-- 2. Model + Operation · Protocol -->
                  <TableCell class="max-w-60 align-middle">
                    <div class="flex min-w-0 items-center gap-1.5">
                      <Tooltip :delay-duration="250">
                        <TooltipTrigger as-child>
                          <span
                            class="min-w-0 truncate text-xs font-medium sm:text-[13px]"
                            :class="record.logical_model_name ? 'text-sky-700' : 'text-gray-900'"
                          >
                            {{ recordDisplayModelName(record) }}
                          </span>
                        </TooltipTrigger>
                        <TooltipContent class="max-w-xs rounded-md bg-gray-900 px-2.5 py-1.5 text-xs text-white shadow-sm">
                          <p class="break-all font-mono">{{ record.requested_model_name ?? recordDisplayModelName(record) }}</p>
                          <p
                            v-if="record.logical_model_name && record.physical_model_name"
                            class="mt-0.5 text-[11px] text-gray-300"
                          >
                            {{ t("selfRecords.physical") }}: {{ record.physical_model_name }}
                          </p>
                        </TooltipContent>
                      </Tooltip>
                    </div>
                    <p class="mt-0.5 truncate text-[11px] text-gray-400">
                      {{ operationLabel(record.operation) }} · {{ protocolLabel(record.downstream_protocol) }}
                    </p>
                  </TableCell>

                  <!-- 3. API Key -->
                  <TableCell class="max-w-44 align-middle">
                    <div class="min-w-0" :aria-label="recordKeyText(record)">
                      <p class="truncate text-xs font-medium text-gray-700">{{ record.key_name }}</p>
                      <p class="mt-0.5 truncate font-mono text-[11px] text-gray-400">{{ record.key_mask }}</p>
                    </div>
                  </TableCell>

                  <!-- 4. Status -->
                  <TableCell class="align-middle whitespace-nowrap">
                    <Badge
                      variant="secondary"
                      class="inline-flex items-center gap-1.5 rounded-full border-0 px-2 py-0 text-[11px] leading-5 font-medium"
                      :class="statusPillClass(record.status)"
                    >
                      <span class="size-1.5 rounded-full" :class="statusDotClass(record.status)" aria-hidden="true" />
                      <span>{{ t(`selfRecords.statusValue.${record.status}`) }}</span>
                    </Badge>
                  </TableCell>

                  <!-- 5. Input / Output (icon-prefixed) & Cache rate -->
                  <TableCell
                    class="align-middle whitespace-nowrap"
                    :aria-label="usage(record)"
                    data-self-record-tokens
                  >
                    <template v-if="hasKnownTokens(record)">
                      <div class="flex items-center gap-2.5 text-xs tabular-nums">
                        <Tooltip :delay-duration="200">
                          <TooltipTrigger as-child>
                            <span class="inline-flex items-center gap-1 text-gray-800">
                              <ArrowUp class="size-3 shrink-0 text-gray-400" aria-hidden="true" />
                              <span>{{ inputTokenText(record) }}</span>
                            </span>
                          </TooltipTrigger>
                          <TooltipContent class="rounded-md bg-gray-900 px-2.5 py-1 text-xs text-white shadow-sm tabular-nums">
                            {{ t("selfRecords.input") }}: {{ inputTokenText(record) }}
                          </TooltipContent>
                        </Tooltip>
                        <Tooltip :delay-duration="200">
                          <TooltipTrigger as-child>
                            <span class="inline-flex items-center gap-1 text-gray-800">
                              <ArrowDown class="size-3 shrink-0 text-gray-400" aria-hidden="true" />
                              <span>{{ outputTokenText(record) }}</span>
                            </span>
                          </TooltipTrigger>
                          <TooltipContent class="rounded-md bg-gray-900 px-2.5 py-1 text-xs text-white shadow-sm tabular-nums">
                            {{ t("selfRecords.output") }}: {{ outputTokenText(record) }}
                          </TooltipContent>
                        </Tooltip>
                      </div>
                      <div v-if="cacheRateText(record)" class="mt-0.5">
                        <Tooltip :delay-duration="200">
                          <TooltipTrigger as-child>
                            <span
                              class="inline-flex items-center gap-1 text-[11px] tabular-nums"
                              :class="cacheRateText(record) === '0%' ? 'text-gray-400' : 'text-emerald-700'"
                            >
                              <Layers class="size-2.5 shrink-0" aria-hidden="true" />
                              <span>{{ cacheRateText(record) }}</span>
                            </span>
                          </TooltipTrigger>
                          <TooltipContent class="rounded-md bg-gray-900 px-2.5 py-1 text-xs text-white shadow-sm tabular-nums">
                            {{ t("selfRecords.cacheRate") }}: {{ cacheRateText(record) }}
                          </TooltipContent>
                        </Tooltip>
                      </div>
                    </template>
                    <span v-else class="text-xs text-gray-400">{{ t("selfRecords.unknown") }}</span>
                  </TableCell>

                  <!-- 6. Latency / TPS -->
                  <TableCell class="align-middle whitespace-nowrap tabular-nums">
                    <div class="text-xs font-medium text-gray-800" data-self-record-duration>
                      {{ recordSecondsText(record.total_duration_ms) ? `${recordSecondsText(record.total_duration_ms)} s` : "/" }}
                    </div>
                    <div class="mt-0.5 text-[11px] text-gray-400" data-self-record-tps>
                      {{ recordSpeedText(record) ? `${recordSpeedText(record)} tok/s` : "/" }}
                    </div>
                  </TableCell>

                  <!-- 7. Debit Amount -->
                  <TableCell class="align-middle whitespace-nowrap text-right tabular-nums">
                    <div class="text-xs font-semibold text-gray-900">
                      {{ debitAmount(record) }}
                    </div>
                    <div
                      v-if="debitSettlementNote(record)"
                      class="mt-0.5 text-[11px] font-medium text-amber-700"
                    >
                      {{ debitSettlementNote(record) }}
                    </div>
                  </TableCell>

                  <!-- 8. Timestamp -->
                  <TableCell class="align-middle whitespace-nowrap text-right font-mono text-[11px] text-gray-500 tabular-nums">
                    {{ formatTimestamp(record.received_at, locale) }}
                  </TableCell>

                  <!-- 9. Detail Trigger -->
                  <TableCell class="w-10 align-middle text-right">
                    <Tooltip :delay-duration="250">
                      <TooltipTrigger as-child>
                        <Button
                          type="button"
                          variant="ghost"
                          size="icon"
                          class="size-7 min-h-0 sm:size-7 sm:min-h-0 rounded-md text-gray-400 transition-colors group-hover:text-gray-700 hover:bg-gray-100 hover:text-gray-900"
                          :aria-label="t('common.details')"
                          :data-self-record-detail="record.request_id"
                          @click.stop="openDetail(record, $event)"
                        >
                          <ChevronRight class="size-4" />
                        </Button>
                      </TooltipTrigger>
                      <TooltipContent class="rounded-md bg-gray-900 px-2.5 py-1 text-xs text-white shadow-sm">
                        {{ t("common.details") }}
                      </TooltipContent>
                    </Tooltip>
                  </TableCell>
                </TableRow>
              </TableBody>
            </Table>
          </template>
        </div>

        <!-- Pagination Footer -->
        <footer
          class="flex shrink-0 flex-wrap items-center justify-between gap-2 border-t border-gray-100 pt-3 text-xs"
          data-self-record-pagination
        >
          <span class="text-gray-500 tabular-nums">
            {{ t("selfRecords.pageCount", { page, total: result?.total ?? 0 }) }}
            <span v-if="listCurrency" class="ml-2 text-gray-400 md:hidden">{{ listCurrency }}</span>
          </span>
          <div class="flex items-center gap-1.5">
            <Button
              type="button"
              variant="outline"
              size="sm"
              class="h-8 min-h-0 sm:h-8 sm:min-h-0 gap-1 rounded-md border-gray-200 bg-white px-2.5 text-xs text-gray-700 shadow-none hover:bg-gray-50 hover:text-gray-900"
              :disabled="loading || page <= 1"
              @click="go(page - 1)"
            >
              <ChevronLeft class="size-3.5" aria-hidden="true" />
              <span>{{ t("selfRecords.previous") }}</span>
            </Button>
            <Button
              type="button"
              variant="outline"
              size="sm"
              class="h-8 min-h-0 sm:h-8 sm:min-h-0 gap-1 rounded-md border-gray-200 bg-white px-2.5 text-xs text-gray-700 shadow-none hover:bg-gray-50 hover:text-gray-900"
              :disabled="loading || !result?.next_cursor"
              @click="go(page + 1)"
            >
              <span>{{ t("selfRecords.next") }}</span>
              <ChevronRight class="size-3.5" aria-hidden="true" />
            </Button>
          </div>
        </footer>
      </div>

      <!-- Request Detail Overview Dialog / Drawer -->
      <SelfRecordOverview
        :open="Boolean(selectedId)"
        @close="dismissDetail"
        @close-auto-focus="restoreDetailFocus"
      >
        <!-- Detail Loading Skeleton -->
        <div v-if="detailLoading" role="status" class="flex flex-col gap-5 pb-4">
          <span class="sr-only">{{ t("common.loading") }}</span>
          <div class="space-y-2">
            <div class="flex items-center justify-between gap-3">
              <Skeleton class="h-5 w-48" />
              <Skeleton class="h-5 w-14 rounded-full" />
            </div>
            <Skeleton class="h-3.5 w-64" />
          </div>
          <Skeleton class="h-24 w-full rounded-lg" />
          <Skeleton class="h-16 w-full rounded-lg" />
          <Skeleton class="h-40 w-full rounded-lg" />
        </div>

        <SelfErrorNotice v-else-if="detailUnavailable" context="query" reason="NOT_FOUND" :title="t('selfRecords.unavailable')" />

        <SelfErrorNotice
          v-else-if="detailError"
          context="query"
          :reason="detailReason"
          :title="t('selfRecords.detailFailed')"
          retry-read
          @retry="loadDetail"
        />

        <div v-else-if="detail" class="flex min-w-0 flex-col gap-5 pb-4">
          <!-- Hero Summary Strip -->
          <div class="flex flex-col gap-1.5">
            <div class="flex flex-wrap items-center justify-between gap-2">
              <p class="min-w-0 break-words text-base font-semibold tracking-tight text-gray-900">
                {{ detail.summary.requested_model_name ?? recordDisplayModelName(detail.summary) }}
              </p>
              <Badge
                variant="secondary"
                class="inline-flex shrink-0 items-center gap-1.5 rounded-full border-0 px-2.5 py-0.5 text-xs font-medium"
                :class="statusPillClass(detail.summary.status)"
              >
                <span class="size-1.5 rounded-full" :class="statusDotClass(detail.summary.status)" aria-hidden="true" />
                <span>{{ t(`selfRecords.statusValue.${detail.summary.status}`) }}</span>
              </Badge>
            </div>
            <div class="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-gray-500">
              <span v-if="detail.summary.provider_name" class="font-medium text-gray-700">
                {{ detail.summary.provider_name }}
              </span>
              <span v-if="detail.summary.provider_name" class="text-gray-300" aria-hidden="true">·</span>
              <span>
                {{ operationLabel(detail.summary.operation) }} · {{ protocolLabel(detail.summary.downstream_protocol) }}
              </span>
              <span class="text-gray-300" aria-hidden="true">·</span>
              <span class="font-mono tabular-nums">
                {{ formatTimestamp(detail.summary.received_at, locale) }}
              </span>
            </div>
          </div>

          <!-- Metadata Panel (with copyable Request ID) -->
          <dl class="grid min-w-0 grid-cols-1 gap-x-6 gap-y-3 rounded-lg border border-gray-200/80 bg-gray-50/60 p-3.5 text-xs sm:grid-cols-2">
            <div class="min-w-0 sm:col-span-2">
              <dt class="text-[11px] font-medium text-gray-400">{{ t("selfRecords.requestId") }}</dt>
              <dd class="mt-1 flex min-w-0 items-center gap-1.5">
                <span class="min-w-0 break-all font-mono text-xs text-gray-800">
                  {{ detail.summary.request_id }}
                </span>
                <Tooltip :delay-duration="200">
                  <TooltipTrigger as-child>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      class="size-6 min-h-0 sm:size-6 sm:min-h-0 shrink-0 rounded-md text-gray-400 hover:bg-gray-200/70 hover:text-gray-900"
                      :aria-label="t('selfRecords.copyRequestId')"
                      data-copy-request-id
                      @click="copyRequestId(detail.summary.request_id)"
                    >
                      <Check
                        v-if="copiedRequestId === detail.summary.request_id"
                        class="size-3.5 text-emerald-600"
                        aria-hidden="true"
                      />
                      <Copy v-else class="size-3.5" aria-hidden="true" />
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent class="rounded-md bg-gray-900 px-2.5 py-1 text-xs text-white shadow-sm">
                    {{
                      copiedRequestId === detail.summary.request_id
                        ? t("selfRecords.requestIdCopied")
                        : t("selfRecords.copyRequestId")
                    }}
                  </TooltipContent>
                </Tooltip>
              </dd>
            </div>
            <div class="min-w-0">
              <dt class="text-[11px] font-medium text-gray-400">{{ t("selfRecords.key") }}</dt>
              <dd
                class="mt-1 flex min-w-0 items-baseline gap-1.5 whitespace-nowrap"
                :aria-label="recordKeyText(detail.summary)"
                data-self-record-key
              >
                <span class="min-w-0 truncate font-medium text-gray-800">{{ detail.summary.key_name }}</span>
                <span class="shrink-0 font-mono text-[11px] text-gray-400"> {{ detail.summary.key_mask }}</span>
              </dd>
            </div>
            <div class="min-w-0">
              <dt class="text-[11px] font-medium text-gray-400">{{ t("selfRecords.provider") }}</dt>
              <dd class="mt-1 break-words font-medium text-gray-800">
                {{ detail.summary.provider_name ?? "/" }}
              </dd>
            </div>
            <div class="min-w-0">
              <dt class="text-[11px] font-medium text-gray-400">{{ t("selfRecords.physical") }}</dt>
              <dd class="mt-1 break-words font-mono text-gray-800">
                {{ detail.summary.physical_model_name ?? "/" }}
              </dd>
            </div>
            <div v-if="detail.summary.logical_model_name" class="min-w-0">
              <dt class="text-[11px] font-medium text-gray-400">{{ t("selfRecords.logical") }}</dt>
              <dd class="mt-1 break-words font-mono text-sky-700">
                {{ detail.summary.logical_model_name }}
              </dd>
            </div>
          </dl>

          <!-- Performance & Token KPI Strip -->
          <dl
            class="grid grid-cols-2 gap-px overflow-hidden rounded-lg border border-gray-200/80 bg-gray-200/80 sm:grid-cols-3"
            :class="overviewMetrics.length === 6 ? 'lg:grid-cols-6' : 'lg:grid-cols-5'"
            data-self-record-metrics
          >
            <div
              v-for="metric in overviewMetrics"
              :key="metric.key"
              class="min-w-0 bg-white px-3 py-2.5"
              :class="overviewMetrics.length === 5 && 'last:col-span-2 sm:last:col-span-2 lg:last:col-span-1'"
              :data-self-record-metric="metric.key"
            >
              <dt class="flex items-center gap-1 text-[11px] font-medium text-gray-400">
                <ArrowUp v-if="metric.key === 'input'" class="size-3 shrink-0" aria-hidden="true" />
                <ArrowDown v-else-if="metric.key === 'output'" class="size-3 shrink-0" aria-hidden="true" />
                <Layers v-else-if="metric.key === 'cache'" class="size-3 shrink-0" aria-hidden="true" />
                <span class="truncate">{{ metric.label }}</span>
                <span v-if="metric.unit" class="shrink-0 text-gray-300">({{ metric.unit }})</span>
              </dt>
              <dd class="mt-1 truncate text-sm font-semibold text-gray-900 tabular-nums">
                {{ metric.value }}
              </dd>
            </div>
          </dl>

          <!-- Historical Error Guidance -->
          <SelfErrorNotice v-if="detail.summary.error" context="history" :history="detail.summary.error" :request-id="detail.summary.request_id" />

          <!-- Usage & Pricing Breakdown -->
          <WalletPricingComponents
            :billing="detail.billing"
            :consumption="detail.summary.consumption"
          />

          <!-- Sensitive Content Summary -->
          <SensitiveContentSummary :summary="detail.sensitive_content" v-if="hasSensitiveMatches" />
        </div>
      </SelfRecordOverview>
    </div>
  </div>
</template>
