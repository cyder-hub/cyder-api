<script setup lang="ts">
import { createInitialRead } from "@/services/initialRead";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { selfQueryReason } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import WalletPricingComponents from "./WalletPricingComponents.vue";
import SensitiveContentSummary from "@/components/sensitive-content/SensitiveContentSummary.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import SelfRecordOverview from "./SelfRecordOverview.vue";
import { sensitiveSummaryView } from "@/components/sensitive-content/summaryView";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import SelfRecordModelFilter from "./SelfRecordModelFilter.vue";
import SelfRecordDateTimePicker from "./SelfRecordDateTimePicker.vue";
import { useAppI18n } from "@/i18n";
import { accountVerificationState, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { getSelfRecordDetail, listSelfRecordOptions, listSelfRecords } from "@/services/selfRecords";
import { beginPageMeasurement } from "@/services/performance";
import type { SelfRecordDetail, SelfRecordOption, SelfRecordPage, SelfRecordSummary } from "@/services/types/selfRecords";
import { formatTimestamp } from "@/utils/datetime";
import { RECORD_OPERATIONS, RECORD_PROTOCOLS, RECORD_STATUSES, recordDecimalText, recordTokenText, recordKeyText, recordSecondsText, recordSpeedText, recordCacheText, recordModelSelection, recordOptionLabel, recordTimeBounds, recordFiltersFromQuery, recordRequestIdFromQuery, recordDetailUnavailable, recordRouteFiltersChanged, type SelfRecordFilters } from "./recordState";

function operationLabel(value: string): string { return RECORD_OPERATIONS.includes(value as typeof RECORD_OPERATIONS[number]) ? t(`selfRecords.operationValue.${value as typeof RECORD_OPERATIONS[number]}`) : t("selfRecords.unknown"); }
function protocolLabel(value: string): string { return RECORD_PROTOCOLS.includes(value as typeof RECORD_PROTOCOLS[number]) ? t(`selfRecords.protocolValue.${value as typeof RECORD_PROTOCOLS[number]}`) : t("selfRecords.unknown"); }
const { t, locale } = useAppI18n();
const route = useRoute();
const router = useRouter();
const filters = ref<SelfRecordFilters>(recordFiltersFromQuery(route.query));
const linkedModelLabel = computed(() => typeof route.query.model_label === "string" ? route.query.model_label.slice(0, 200) : t("selfRecords.model"));
const linkedKeyLabel = computed(() => typeof route.query.key_label === "string" ? route.query.key_label.slice(0, 200) : t("selfRecords.key"));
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
const draftFrom = ref(filters.value.received_at_from === undefined ? "" : localInput(filters.value.received_at_from));
const draftTo = ref(filters.value.received_at_to === undefined ? "" : localInput(filters.value.received_at_to));
const timeError = ref(false);
const detailOrigin = ref<HTMLElement | null>(null);
let openedFromList = false;
const selectedId = ref(recordRequestIdFromQuery(route.query));
const detail = ref<SelfRecordDetail | null>(null);
const detailLoading = ref(false);
const detailError = ref(false);
const detailReason = ref<SelfQueryReason>("UNAVAILABLE");
const detailUnavailable = ref(false);
let listRequest: AbortController | null = null;
let readSignature = "";
let optionRequest: AbortController | null = null;
let detailRequest: AbortController | null = null;

function visibleOptions(kind: SelfRecordOption["kind"], selected: SelfRecordOption | null): SelfRecordOption[] {
  const byId = new Map<string, SelfRecordOption>();
  for (const item of [...currentOptions.value, ...options.value]) if (item.kind === kind && !byId.has(item.id)) byId.set(item.id, item);
  if (selected && !byId.has(selected.id)) byId.set(selected.id, selected);
  return [...byId.values()];
}
const physicalOptions = computed(() => visibleOptions("PHYSICAL", selectedPhysical.value));
const logicalOptions = computed(() => visibleOptions("LOGICAL", selectedLogical.value));
const modelOptions = computed(() => [...physicalOptions.value, ...logicalOptions.value]);
const modelLabel = computed(() => {
  const names = [filters.value.model_id === undefined ? null : physicalOptions.value.find(option => option.id === String(filters.value.model_id)), filters.value.logical_model_id === undefined ? null : logicalOptions.value.find(option => option.id === String(filters.value.logical_model_id))];
  return names.map((option, index) => option ? recordOptionLabel(option) : (index === 0 ? filters.value.model_id : filters.value.logical_model_id) !== undefined ? linkedModelLabel.value : "").filter(Boolean).join(" · ") || t("selfRecords.all");
});
const hasFilters = computed(() => Object.values(filters.value).some(value => value !== undefined));
const hasMoreOptions = computed(() => options.value.length < optionTotal.value);
const listCurrency = computed(() => result.value?.items.find(record => record.consumption.currency)?.consumption.currency);
const hasSensitiveMatches = computed(() => {
  const view = sensitiveSummaryView(detail.value?.sensitive_content);
  return view.state === "PRESENT" && (view.candidates > 0 || view.replacements > 0 || view.mappings > 0 || view.restorations > 0 || view.rules.some(rule => rule.candidates > 0 || rule.replacements > 0));
});

async function load(): Promise<void> {
  if (accountVerificationState().pending) return;
  const signature=JSON.stringify([filters.value,cursors.value[page.value-1],page.value]);
  if(listRequest && readSignature===signature)return;
  listRequest?.abort();
  const current = new AbortController();
  listRequest = current;
  readSignature=signature;
  loading.value = true;
  error.value = false; listReason.value = "UNAVAILABLE";
  const measurement = beginPageMeasurement("RECORDS");
  let outcome: "SUCCESS"|"FAILURE"|"CANCELLED" = "CANCELLED";
  try {
    const data = await listSelfRecords(filters.value, cursors.value[page.value - 1] ?? null, current.signal,measurement?.parent_id);
    if (current.signal.aborted || listRequest !== current) return;
    measurement?.ready(); result.value = data;
    loadedPages.value[page.value - 1] = data;
    cursors.value[page.value] = data.next_cursor;
    outcome="SUCCESS";
  } catch (failure) {
    if (!current.signal.aborted && listRequest === current) { outcome="FAILURE";error.value = true; listReason.value = selfQueryReason(failure); }
  } finally {
    if (listRequest === current) { loading.value = false; listRequest = null; }
    measurement?.finish(outcome);
  }
}

async function loadOptions(reset: boolean): Promise<void> {
  optionRequest?.abort();
  const current = new AbortController();
  optionRequest = current;
  optionsLoading.value = true;
  optionError.value = false; optionReason.value = "UNAVAILABLE";
  const offset = reset ? 0 : options.value.length;
  try {
    const data = await listSelfRecordOptions(optionSearch.value.trim(), offset, current.signal);
    if (current.signal.aborted || optionRequest !== current) return;
    currentOptions.value = data.current_items;
    options.value = reset ? data.items : [...options.value, ...data.items];
    optionTotal.value = data.total;
  } catch (failure) {
    if (!current.signal.aborted && optionRequest === current) { optionError.value = true; optionReason.value = selfQueryReason(failure); }
  } finally {
    if (optionRequest === current) { optionsLoading.value = false; optionRequest = null; }
  }
}

function changeFilters(next: SelfRecordFilters): void {
  filters.value = next;
  page.value = 1;
  cursors.value = [null];
  loadedPages.value = [];
  result.value = null;
  void load();
}
function chooseModel(option: SelfRecordOption | null): void {
  selectedPhysical.value = option?.kind === "PHYSICAL" ? option : null;
  selectedLogical.value = option?.kind === "LOGICAL" ? option : null;
  modelOpen.value = false;
  changeFilters(recordModelSelection(filters.value, option));
}
function chooseStatus(value: string): void {
  changeFilters({ ...filters.value, status: value === "ALL" ? undefined : value as SelfRecordFilters["status"] });
}
function chooseOperation(value: string): void {
  changeFilters({ ...filters.value, operation: value === "ALL" ? undefined : value as SelfRecordFilters["operation"] });
}
function chooseProtocol(value: string): void {
  changeFilters({ ...filters.value, downstream_protocol: value === "ALL" ? undefined : value as SelfRecordFilters["downstream_protocol"] });
}
function localInput(timestamp: number): string {
  const value = new Date(timestamp - new Date(timestamp).getTimezoneOffset() * 60_000);
  return value.toISOString().slice(0, 23);
}
function chooseTimeBound(bound: "from" | "to", value: string): void {
  if (bound === "from") draftFrom.value = value; else draftTo.value = value;
  const complete = [draftFrom.value, draftTo.value].every(draft => !draft || /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,3})?$/.test(draft));
  if (!complete) { timeError.value = false; return; }
  const bounds = recordTimeBounds(draftFrom.value, draftTo.value);
  if (!bounds) { timeError.value = true; return; }
  timeError.value = false;
  if (bounds.received_at_from !== filters.value.received_at_from || bounds.received_at_to !== filters.value.received_at_to) changeFilters({ ...filters.value, ...bounds });
}
function reset(): void {
  modelOpen.value = false; optionSearch.value = ""; selectedPhysical.value = null; selectedLogical.value = null;
  draftFrom.value = ""; draftTo.value = ""; timeError.value = false;
  changeFilters({}); void loadOptions(true);
}
function go(next: number): void {
  if (next < 1 || (next > page.value && !result.value?.next_cursor) || (next < page.value && cursors.value[next - 1] === undefined)) return;
  page.value = next;
  if (loadedPages.value[next - 1]) {
    listRequest?.abort();
    result.value = loadedPages.value[next - 1];
    loading.value = false;
    error.value = false; listReason.value = "UNAVAILABLE";
  } else { result.value = null; void load(); }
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
  detailError.value = false; detailReason.value = "UNAVAILABLE";
  detailUnavailable.value = false;
  try {
    const data = await getSelfRecordDetail(selectedId.value, current.signal);
    if (!current.signal.aborted && detailRequest === current) detail.value = data;
  } catch (error) {
    if (!current.signal.aborted && detailRequest === current) { detailUnavailable.value = recordDetailUnavailable(error); detailError.value = !detailUnavailable.value; detailReason.value = selfQueryReason(error); }
  } finally {
    if (detailRequest === current) { detailLoading.value = false; detailRequest = null; }
  }
}
function restoreDetailFocus(event: Event): void {
  event.preventDefault();
  detailOrigin.value?.focus({ preventScroll: true });
}
function closeDetail(): void { detailRequest?.abort(); selectedId.value = ""; detail.value = null; detailUnavailable.value = false; }
function dismissDetail(): void {
  if (!selectedId.value) return;
  // Close immediately so repeated overlay events cannot navigate back twice.
  closeDetail();
  if (openedFromList) router.back();
  else void router.replace({ query: { ...route.query, request_id: undefined } });
}
function clearScope(): void {
  listRequest?.abort(); optionRequest?.abort(); closeDetail();
  filters.value = {}; cursors.value = [null]; loadedPages.value = []; page.value = 1;
  result.value = null; options.value = []; currentOptions.value = []; optionTotal.value = 0;
  error.value = false; optionError.value = false; detailError.value = false; listReason.value = "UNAVAILABLE"; optionReason.value = "UNAVAILABLE"; detailReason.value = "UNAVAILABLE";
  selectedPhysical.value = null; selectedLogical.value = null;
  modelOpen.value = false; optionSearch.value = ""; openedFromList = false; detailOrigin.value = null;
  draftFrom.value = ""; draftTo.value = ""; timeError.value = false;
}
const stopScope = onAccountScopeChange(clearScope);
const initialRead=createInitialRead(()=>{void load();void loadOptions(true);if(selectedId.value)void loadDetail();},()=>accountVerificationState().pending);
const stopVerification = onAccountVerificationChange((state) => {
  if (state.pending) {listRequest?.abort();listRequest=null;optionRequest?.abort();optionRequest=null;loading.value=false;optionsLoading.value=false;closeDetail();modelOpen.value=false;}
  else initialRead();
});
watch(() => route.query, (query, previous) => {
  closeDetail();
  if (recordRouteFiltersChanged(query, previous)) {
    changeFilters(recordFiltersFromQuery(query));
    draftFrom.value = filters.value.received_at_from === undefined ? "" : localInput(filters.value.received_at_from);
    draftTo.value = filters.value.received_at_to === undefined ? "" : localInput(filters.value.received_at_to);
  }
  selectedId.value = recordRequestIdFromQuery(query);
  if (selectedId.value) void loadDetail();
  else openedFromList = false;
});
onMounted(initialRead);
onBeforeUnmount(() => { stopScope(); stopVerification(); clearScope(); });

function usage(record: SelfRecordSummary): string {
  const input = record.usage.known_input_tokens;
  const output = record.usage.known_output_tokens;
  const count = (value: string | number) => recordTokenText(String(value), locale.value);
  const quantities = input === null && output === null ? t("selfRecords.unknown") : `${input === null ? "?" : count(input)} / ${output === null ? "?" : count(output)}`;
  return `${quantities} · ${recordCacheText(record.usage) ?? "/"}`;
}
type OverviewMetric = { key: string; label: string; value: string; unit?: string };
const overviewMetrics = computed<OverviewMetric[]>(() => {
  const record = detail.value?.summary;
  if (!record) return [];
  const metrics: OverviewMetric[] = [
    { key: "tps", label: t("selfRecords.tps"), unit: "tok/s", value: recordSpeedText(record) ?? "/" },
    { key: "duration", label: t("selfRecords.totalDuration"), unit: "s", value: recordSecondsText(record.total_duration_ms) ?? "/" },
  ];
  if (record.actual_response_mode === "STREAMING" && record.first_token_after_ms !== null) {
    metrics.push({ key: "ttft", label: t("selfRecords.ttft"), unit: "s", value: recordSecondsText(record.first_token_after_ms) ?? "/" });
  }
  for (const [key, label, quantity] of [["input", t("selfRecords.input"), record.usage.known_input_tokens], ["output", t("selfRecords.output"), record.usage.known_output_tokens]] as const) {
    metrics.push({ key, label, value: recordTokenText(quantity, locale.value) ?? "/" });
  }
  metrics.push({ key: "cache", label: t("selfRecords.cacheRate"), value: recordCacheText(record.usage) ?? "/" });
  return metrics;
});
function debit(record: SelfRecordSummary): string {
  const amount = recordDecimalText(record.consumption.amount) ?? t(`selfRecords.consumption.${record.consumption.state}`);
  const status = record.consumption.settlement_status;
  return status === "PARTIALLY_SETTLED" || status === "UNSETTLED" ? `${amount} · ${t(`recordMoneyLabels.status.${status}`)}` : amount;
}
</script>

<template>
  <div class="app-page flex min-h-0 flex-1 flex-col overflow-hidden [@media(max-height:600px)]:overflow-y-auto" data-self-records-scroll>
    <div class="app-page-shell min-h-0 flex-1 [@media(max-height:600px)]:min-h-[36rem]" data-self-records>
      <div class="flex min-h-0 flex-1 flex-col gap-3" data-self-records-list>
        <div class="shrink-0 border-b border-border pb-3" data-self-record-filters>
          <FieldGroup class="grid grid-cols-2 items-end gap-x-3 gap-y-2 sm:grid-cols-12 2xl:grid-cols-[minmax(0,1.5fr)_repeat(3,minmax(0,1fr))_repeat(2,minmax(0,1.7fr))_auto]">
            <Field class="min-w-0 gap-1 sm:col-span-4 2xl:col-span-1">
              <FieldLabel class="text-xs font-normal text-muted-foreground">{{ t('selfRecords.model') }}</FieldLabel>
              <SelfRecordModelFilter v-model:open="modelOpen" v-model:search="optionSearch" :label="modelLabel" :options="modelOptions" :model-id="filters.model_id" :logical-model-id="filters.logical_model_id" :loading="optionsLoading" :has-more="hasMoreOptions" @select="chooseModel" @search="loadOptions(true)" @more="loadOptions(false)">
                <SelfErrorNotice v-if="optionError" context="query" :reason="optionReason" :title="t('selfRecords.optionsFailed')" retry-read @retry="loadOptions(true)" />
              </SelfRecordModelFilter>
            </Field>
            <Field class="min-w-0 gap-1 sm:col-span-2 2xl:col-span-1">
              <FieldLabel for="self-record-status" class="text-xs font-normal text-muted-foreground">{{ t('selfRecords.status') }}</FieldLabel>
              <Select :model-value="filters.status ?? 'ALL'" @update:model-value="chooseStatus(String($event))"><SelectTrigger id="self-record-status" class="w-full" data-self-record-status><SelectValue /></SelectTrigger><SelectContent><SelectGroup><SelectItem value="ALL">{{ t('selfRecords.all') }}</SelectItem><SelectItem v-for="value in RECORD_STATUSES" :key="value" :value="value">{{ t(`selfRecords.statusValue.${value}`) }}</SelectItem></SelectGroup></SelectContent></Select>
            </Field>
            <Field class="min-w-0 gap-1 sm:col-span-3 2xl:col-span-1">
              <FieldLabel for="self-record-operation" class="text-xs font-normal text-muted-foreground">{{ t('selfRecords.operation') }}</FieldLabel>
              <Select :model-value="filters.operation ?? 'ALL'" @update:model-value="chooseOperation(String($event))"><SelectTrigger id="self-record-operation" class="w-full" data-self-record-operation><SelectValue /></SelectTrigger><SelectContent><SelectGroup><SelectItem value="ALL">{{ t('selfRecords.all') }}</SelectItem><SelectItem v-for="value in RECORD_OPERATIONS" :key="value" :value="value">{{ t(`selfRecords.operationValue.${value}`) }}</SelectItem></SelectGroup></SelectContent></Select>
            </Field>
            <Field class="min-w-0 gap-1 sm:col-span-3 2xl:col-span-1">
              <FieldLabel for="self-record-protocol" class="text-xs font-normal text-muted-foreground">{{ t('selfRecords.protocol') }}</FieldLabel>
              <Select :model-value="filters.downstream_protocol ?? 'ALL'" @update:model-value="chooseProtocol(String($event))"><SelectTrigger id="self-record-protocol" class="w-full" data-self-record-protocol><SelectValue /></SelectTrigger><SelectContent><SelectGroup><SelectItem value="ALL">{{ t('selfRecords.all') }}</SelectItem><SelectItem v-for="value in RECORD_PROTOCOLS" :key="value" :value="value">{{ t(`selfRecords.protocolValue.${value}`) }}</SelectItem></SelectGroup></SelectContent></Select>
            </Field>
            <SelfRecordDateTimePicker id="self-record-from" :model-value="draftFrom" @update:model-value="chooseTimeBound('from', $event)" class="col-span-2 min-w-0 sm:col-span-5 2xl:col-span-1" :label="t('selfRecords.from')" :invalid="timeError" />
            <SelfRecordDateTimePicker id="self-record-to" :model-value="draftTo" @update:model-value="chooseTimeBound('to', $event)" class="col-span-2 min-w-0 sm:col-span-5 2xl:col-span-1" :label="t('selfRecords.toExclusive')" :invalid="timeError" />
            <div class="col-span-2 flex items-center justify-end gap-2 2xl:col-span-1">
              <Button type="button" variant="ghost" :disabled="!hasFilters && !draftFrom && !draftTo" data-self-record-reset @click="reset">{{ t('selfRecords.reset') }}</Button>
            </div>
          </FieldGroup>
          <p v-if="timeError" role="alert" class="mt-2 text-xs text-destructive">{{ t('selfRecords.invalidTime') }}</p>
          <p v-if="filters.api_key_id" class="mt-2 text-xs text-muted-foreground" data-statistics-record-filters>{{ t('selfRecords.key') }}: {{ linkedKeyLabel }}</p>
        </div>

        <div class="min-h-0 flex-1 overflow-hidden" data-self-record-table-area>
          <SelfErrorNotice v-if="error" context="query" :reason="listReason" :title="t('selfRecords.loadFailed')" retry-read @retry="load" />
          <p v-else-if="loading" role="status" class="py-10 text-sm text-muted-foreground">{{ t('common.loading') }}</p>
          <p v-else-if="result?.total === 0" class="py-10 text-center text-sm text-muted-foreground">{{ t('selfRecords.empty') }}</p>
          <template v-else-if="result">
            <div class="h-full overflow-y-auto overscroll-contain md:hidden" data-self-record-mobile-list>
              <article v-for="record in result.items" :key="record.request_id" :data-self-record-id="record.request_id" class="flex flex-col gap-2 border-b border-border py-3 text-xs">
                <div class="flex items-start justify-between gap-3"><p class="min-w-0 break-words text-sm font-medium">{{ record.requested_model_name }}</p><Badge :variant="record.status === 'SUCCESS' ? 'secondary' : 'outline'">{{ t(`selfRecords.statusValue.${record.status}`) }}</Badge></div>
                <p class="flex min-w-0 items-baseline gap-1 whitespace-nowrap" :aria-label="recordKeyText(record)"><span class="min-w-0 truncate">{{ record.key_name }}</span><span class="shrink-0 text-muted-foreground"> {{ record.key_mask }}</span></p>
                <p class="text-muted-foreground">{{ operationLabel(record.operation) }} · {{ protocolLabel(record.downstream_protocol) }}</p>
                <p class="text-muted-foreground">{{ t('selfRecords.inputOutputCache') }}</p>
                <div class="flex flex-wrap justify-between gap-2"><span class="tabular-nums">{{ usage(record) }}</span><span class="font-semibold tabular-nums">{{ debit(record) }}</span></div>
                <dl class="grid grid-cols-2 gap-3"><div><dt class="text-muted-foreground">{{ t('selfRecords.tps') }} (tok/s)</dt><dd class="mt-1 tabular-nums">{{ recordSpeedText(record) ?? '/' }}</dd></div><div><dt class="text-muted-foreground">{{ t('selfRecords.totalDuration') }} (s)</dt><dd class="mt-1 tabular-nums">{{ recordSecondsText(record.total_duration_ms) ?? '/' }}</dd></div></dl>
                <div class="flex items-center justify-between gap-2"><span class="text-muted-foreground">{{ formatTimestamp(record.received_at, locale) }}</span><Button type="button" variant="ghost" size="sm" data-self-record-item :data-self-record-detail="record.request_id" @click="openDetail(record, $event)">{{ t('common.details') }}</Button></div>
              </article>
            </div>
            <Table scroll class="w-full" container-class="hidden md:block" data-self-record-table>
              <TableHeader sticky><TableRow><TableHead>{{ t('selfRecords.model') }}</TableHead><TableHead>{{ t('selfRecords.apiKey') }}</TableHead><TableHead>{{ t('selfRecords.operation') }}</TableHead><TableHead>{{ t('selfRecords.status') }}</TableHead><TableHead>{{ t('selfRecords.inputOutputCache') }}</TableHead><TableHead>{{ t('selfRecords.tps') }} <span class="text-xs font-normal">(tok/s)</span></TableHead><TableHead>{{ t('selfRecords.totalDuration') }} <span class="text-xs font-normal">(s)</span></TableHead><TableHead>{{ t('selfRecords.debit') }}<span v-if="listCurrency" class="ml-1 text-xs font-normal">({{ listCurrency }})</span></TableHead><TableHead>{{ t('selfRecords.time') }}</TableHead><TableHead class="text-right">{{ t('common.actions') }}</TableHead></TableRow></TableHeader>
              <TableBody>
                <TableRow v-for="record in result.items" :key="record.request_id" :data-self-record-id="record.request_id">
                  <TableCell class="max-w-52 whitespace-normal break-words font-medium">{{ record.requested_model_name }}</TableCell>
                  <TableCell class="max-w-64 whitespace-nowrap text-xs"><p class="flex min-w-0 items-baseline gap-1 whitespace-nowrap" :aria-label="recordKeyText(record)"><span class="min-w-0 truncate">{{ record.key_name }}</span><span class="shrink-0 text-muted-foreground"> {{ record.key_mask }}</span></p></TableCell>
                  <TableCell class="text-xs">{{ operationLabel(record.operation) }}</TableCell>
                  <TableCell><Badge :variant="record.status === 'SUCCESS' ? 'secondary' : 'outline'">{{ t(`selfRecords.statusValue.${record.status}`) }}</Badge></TableCell>
                  <TableCell class="whitespace-nowrap text-xs tabular-nums" data-self-record-tokens>{{ usage(record) }}</TableCell>
                  <TableCell class="whitespace-nowrap text-xs tabular-nums" data-self-record-tps>{{ recordSpeedText(record) ?? '/' }}</TableCell>
                  <TableCell class="whitespace-nowrap text-xs tabular-nums" data-self-record-duration>{{ recordSecondsText(record.total_duration_ms) ?? '/' }}</TableCell>
                  <TableCell class="whitespace-nowrap font-semibold tabular-nums">{{ debit(record) }}</TableCell>
                  <TableCell class="whitespace-nowrap text-xs">{{ formatTimestamp(record.received_at, locale) }}</TableCell>
                  <TableCell class="text-right"><Button type="button" variant="ghost" size="sm" :data-self-record-detail="record.request_id" @click="openDetail(record, $event)">{{ t('common.details') }}</Button></TableCell>
                </TableRow>
              </TableBody>
            </Table>
          </template>
        </div>
        <footer class="flex shrink-0 flex-wrap items-center justify-between gap-2 border-t border-border pt-3 text-xs" data-self-record-pagination>
          <span class="text-muted-foreground">{{ t('selfRecords.pageCount', { page, total: result?.total ?? 0 }) }}<span v-if="listCurrency" class="ml-2 md:hidden">{{ listCurrency }}</span></span>
          <div class="flex gap-2"><Button type="button" variant="outline" size="sm" :disabled="loading || page <= 1" @click="go(page - 1)">{{ t('selfRecords.previous') }}</Button><Button type="button" variant="outline" size="sm" :disabled="loading || !result?.next_cursor" @click="go(page + 1)">{{ t('selfRecords.next') }}</Button></div>
        </footer>
      </div>

      <SelfRecordOverview :open="Boolean(selectedId)" @close="dismissDetail" @close-auto-focus="restoreDetailFocus">
          <p v-if="detailLoading" role="status" class="text-sm text-muted-foreground">{{ t('common.loading') }}</p>
          <SelfErrorNotice v-else-if="detailUnavailable" context="query" reason="NOT_FOUND" :title="t('selfRecords.unavailable')" />
          <SelfErrorNotice v-else-if="detailError" context="query" :reason="detailReason" :title="t('selfRecords.detailFailed')" retry-read @retry="loadDetail" />
          <div v-else-if="detail" class="flex min-w-0 max-w-5xl flex-col gap-6 pb-4">
            <div class="flex flex-wrap items-start justify-between gap-4">
              <div class="flex min-w-0 flex-col gap-2"><p class="break-words font-semibold">{{ detail.summary.requested_model_name }}</p><div class="flex flex-wrap items-center gap-2 text-xs text-muted-foreground"><Badge :variant="detail.summary.status === 'SUCCESS' ? 'secondary' : 'outline'">{{ t(`selfRecords.statusValue.${detail.summary.status}`) }}</Badge><span>{{ operationLabel(detail.summary.operation) }} · {{ protocolLabel(detail.summary.downstream_protocol) }}</span><span>{{ formatTimestamp(detail.summary.received_at, locale) }}</span></div></div>

            </div>
            <dl class="grid min-w-0 grid-cols-1 gap-x-6 gap-y-3 text-sm sm:grid-cols-2 lg:grid-cols-3">
              <div class="min-w-0"><dt class="text-xs text-muted-foreground">{{ t('selfRecords.requestId') }}</dt><dd class="mt-1 break-all font-mono text-xs">{{ detail.summary.request_id }}</dd></div>
              <div class="min-w-0"><dt class="text-xs text-muted-foreground">{{ t('selfRecords.key') }}</dt><dd class="mt-1 flex min-w-0 items-baseline gap-1 whitespace-nowrap text-xs" :aria-label="recordKeyText(detail.summary)" data-self-record-key><span class="min-w-0 truncate">{{ detail.summary.key_name }}</span><span class="shrink-0 text-muted-foreground"> {{ detail.summary.key_mask }}</span></dd></div>
              <div class="min-w-0"><dt class="text-xs text-muted-foreground">{{ t('selfRecords.physical') }}</dt><dd class="mt-1 break-words">{{ detail.summary.physical_model_name ?? '/' }}</dd></div>
              <div v-if="detail.summary.logical_model_name" class="min-w-0"><dt class="text-xs text-muted-foreground">{{ t('selfRecords.logical') }}</dt><dd class="mt-1 break-words">{{ detail.summary.logical_model_name }}</dd></div>
            </dl>
            <dl class="grid grid-cols-2 gap-x-6 gap-y-3 sm:grid-cols-3 lg:grid-cols-6" data-self-record-metrics>
              <div v-for="metric in overviewMetrics" :key="metric.key" class="min-w-0" :data-self-record-metric="metric.key">
                <dt class="text-xs text-muted-foreground">{{ metric.label }}<span v-if="metric.unit" class="ml-1">({{ metric.unit }})</span></dt>
                <dd class="mt-1 text-sm tabular-nums">{{ metric.value }}</dd>
              </div>
            </dl>
            <SelfErrorNotice v-if="detail.summary.error" context="history" :history="detail.summary.error" :request-id="detail.summary.request_id" />
            <WalletPricingComponents :billing="detail.billing" :consumption="detail.summary.consumption" />
            <SensitiveContentSummary :summary="detail.sensitive_content" v-if="hasSensitiveMatches" />
          </div>
      </SelfRecordOverview>
    </div>
  </div>
</template>
