<script setup lang="ts">
import { createInitialRead } from "@/services/initialRead";
import { Loader2,RefreshCw } from "lucide-vue-next";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { selfQueryReason } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { buildRecordTimingMetrics, calculateRecordCacheRate } from "@/pages/record/composables/recordListPresentation";
import WalletPricingComponents from "./WalletPricingComponents.vue";
import SensitiveContentSummary from "@/components/sensitive-content/SensitiveContentSummary.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Sheet, SheetContent, SheetHeader, SheetTitle } from "@/components/ui/sheet";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { useAppI18n } from "@/i18n";
import { accountVerificationState, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { getSelfRecordDetail, listSelfRecordOptions, listSelfRecords } from "@/services/selfRecords";
import { beginPageMeasurement } from "@/services/performance";
import type { SelfRecordDetail, SelfRecordOption, SelfRecordPage, SelfRecordSummary } from "@/services/types/selfRecords";
import { formatTimestamp } from "@/utils/datetime";
import { RECORD_OPERATIONS, RECORD_PROTOCOLS, RECORD_STATUSES, recordConsumptionText, recordOptionLabel, recordTimeBounds, recordFiltersFromQuery, recordRequestIdFromQuery, recordDetailUnavailable, recordRouteFiltersChanged, type SelfRecordFilters } from "./recordState";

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
const selectedPhysical = ref<SelfRecordOption | null>(null);
const selectedLogical = ref<SelfRecordOption | null>(null);
const optionTotal = ref(0);
const optionSearch = ref("");
const optionError = ref(false);
const optionReason = ref<SelfQueryReason>("UNAVAILABLE");
const optionsLoading = ref(false);
const advancedOpen = ref(false);
const draftOperation = ref("ALL");
const draftProtocol = ref("ALL");
const draftFrom = ref("");
const draftTo = ref("");
const advancedError = ref(false);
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
  for (const item of options.value) if (item.kind === kind && !byId.has(item.id)) byId.set(item.id, item);
  if (selected) byId.set(selected.id, selected);
  return [...byId.values()];
}
const physicalOptions = computed(() => visibleOptions("PHYSICAL", selectedPhysical.value));
const logicalOptions = computed(() => visibleOptions("LOGICAL", selectedLogical.value));
const hasMoreOptions = computed(() => options.value.length < optionTotal.value);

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
function refresh(): void {
  if (loading.value || accountVerificationState().pending) return;
  changeFilters({ ...filters.value });
}
function chooseModel(value: string): void {
  selectedPhysical.value = physicalOptions.value.find((item) => String(item.id) === value) ?? null;
  changeFilters({ ...filters.value, model_id: value === "ALL" ? undefined : value });
}
function chooseLogical(value: string): void {
  selectedLogical.value = logicalOptions.value.find((item) => String(item.id) === value) ?? null;
  changeFilters({ ...filters.value, logical_model_id: value === "ALL" ? undefined : value });
}
function chooseStatus(value: string): void {
  changeFilters({ ...filters.value, status: value === "ALL" ? undefined : value as SelfRecordFilters["status"] });
}
function chooseSource(value: string): void {
  changeFilters({ ...filters.value, request_source: value === "ALL" ? undefined : value as SelfRecordFilters["request_source"] });
}
function openAdvanced(): void {
  draftOperation.value = filters.value.operation ?? "ALL";
  draftProtocol.value = filters.value.downstream_protocol ?? "ALL";
  draftFrom.value = filters.value.received_at_from === undefined ? "" : localInput(filters.value.received_at_from);
  draftTo.value = filters.value.received_at_to === undefined ? "" : localInput(filters.value.received_at_to);
  advancedError.value = false;
  advancedOpen.value = true;
}
function localInput(timestamp: number): string {
  const value = new Date(timestamp - new Date(timestamp).getTimezoneOffset() * 60_000);
  return value.toISOString().slice(0, 23);
}
function applyAdvanced(): void {
  const bounds = recordTimeBounds(draftFrom.value, draftTo.value);
  if (!bounds) { advancedError.value = true; return; }
  advancedOpen.value = false;
  changeFilters({ ...filters.value, ...bounds,
    operation: draftOperation.value === "ALL" ? undefined : draftOperation.value as SelfRecordFilters["operation"],
    downstream_protocol: draftProtocol.value === "ALL" ? undefined : draftProtocol.value as SelfRecordFilters["downstream_protocol"],
  });
}
function reset(): void { optionSearch.value = ""; selectedPhysical.value = null; selectedLogical.value = null; changeFilters({}); void loadOptions(true); }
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
async function openDetail(record: SelfRecordSummary): Promise<void> {
  selectedId.value = record.request_id;
  await loadDetail();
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
function closeDetail(): void { detailRequest?.abort(); selectedId.value = ""; detail.value = null; detailUnavailable.value = false; }
function dismissDetail(): void {
  closeDetail();
  if (route.query.request_id !== undefined) void router.replace({ query: { ...route.query, request_id: undefined } });
}
function clearScope(): void {
  listRequest?.abort(); optionRequest?.abort(); closeDetail();
  filters.value = {}; cursors.value = [null]; loadedPages.value = []; page.value = 1;
  result.value = null; options.value = []; optionTotal.value = 0;
  error.value = false; optionError.value = false; detailError.value = false; listReason.value = "UNAVAILABLE"; optionReason.value = "UNAVAILABLE"; detailReason.value = "UNAVAILABLE";
  selectedPhysical.value = null; selectedLogical.value = null;
  advancedOpen.value = false;
}
const stopScope = onAccountScopeChange(clearScope);
const initialRead=createInitialRead(()=>{void load();void loadOptions(true);if(selectedId.value)void loadDetail();},()=>accountVerificationState().pending);
const stopVerification = onAccountVerificationChange((state) => {
  if (state.pending) {listRequest?.abort();listRequest=null;optionRequest?.abort();optionRequest=null;loading.value=false;optionsLoading.value=false;closeDetail();advancedOpen.value=false;}
  else initialRead();
});
watch(() => route.query, (query, previous) => { closeDetail(); if (recordRouteFiltersChanged(query, previous)) changeFilters(recordFiltersFromQuery(query)); selectedId.value = recordRequestIdFromQuery(query); if (selectedId.value) void loadDetail(); });
onMounted(initialRead);
onBeforeUnmount(() => { stopScope(); stopVerification(); clearScope(); });

function usage(record: SelfRecordSummary): string {
  const input = record.usage.known_input_tokens;
  const output = record.usage.known_output_tokens;
  const quantities = input === null && output === null ? t("selfRecords.unknown") : `${input === null ? "?" : input} / ${output === null ? "?" : output}`;
  const cache = calculateRecordCacheRate(record.usage.known_cache_read_input_tokens, input);
  return cache === null ? quantities : `${quantities} · ${t("recordPage.table.cacheRate")} ${(cache * 100).toFixed(1)}%`;
}
function timing(record: SelfRecordSummary): string {
  return buildRecordTimingMetrics({ ...record, primary_output_tokens: record.usage.primary_output_tokens }).map(metric =>
    t(`recordV2.timingMetric.${metric.key}`, { value: metric.unit === "ms" ? `${metric.value} ms` : metric.value >= 0.1 ? metric.value.toFixed(1) : metric.value.toPrecision(2) })).join(" · ");
}
function debit(record: SelfRecordSummary): string {
  const value = recordConsumptionText(record.consumption);
  const amount = value === record.consumption.state ? t(`selfRecords.consumption.${value}`) : value;
  const status = record.consumption.settlement_status;
  return status === "PARTIALLY_SETTLED" || status === "UNSETTLED" ? `${amount} · ${t(`recordV22.status.${status}`)}` : amount;
}
</script>

<template>
  <div class="app-page"><div class="app-page-shell space-y-4" data-self-records>
    <div class="flex justify-end"><Button variant="outline" size="sm" :disabled="loading" @click="refresh"><Loader2 v-if="loading" class="animate-spin" /><RefreshCw v-else />{{t('common.refresh')}}</Button></div>
    <div class="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
      <div class="min-w-0"><p class="mb-1 text-xs text-gray-500">{{ t("selfRecords.model") }}</p><Select :model-value="String(filters.model_id ?? 'ALL')" @update:model-value="chooseModel(String($event))"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t("selfRecords.all") }}</SelectItem><SelectItem v-if="filters.model_id && !physicalOptions.some((item) => String(item.id) === String(filters.model_id))" :value="String(filters.model_id)">{{ linkedModelLabel }}</SelectItem><SelectItem v-for="item in physicalOptions" :key="`${item.id}:${item.name}:${item.provider_name}`" :value="String(item.id)">{{ recordOptionLabel(item) }}</SelectItem></SelectContent></Select></div>
      <div class="min-w-0"><p class="mb-1 text-xs text-gray-500">{{ t("selfRecords.status") }}</p><Select :model-value="filters.status ?? 'ALL'" @update:model-value="chooseStatus(String($event))"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t("selfRecords.all") }}</SelectItem><SelectItem v-for="value in RECORD_STATUSES" :key="value" :value="value">{{ t(`selfRecords.statusValue.${value}`) }}</SelectItem></SelectContent></Select></div>
      <div class="min-w-0"><p class="mb-1 text-xs text-gray-500">{{ t("selfRecords.source") }}</p><Select :model-value="filters.request_source ?? 'ALL'" @update:model-value="chooseSource(String($event))"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t("selfRecords.all") }}</SelectItem><SelectItem value="STANDARD">{{ t("selfRecords.sourceValue.STANDARD") }}</SelectItem><SelectItem value="ADMIN_DIAGNOSTIC">{{ t("selfRecords.sourceValue.ADMIN_DIAGNOSTIC") }}</SelectItem></SelectContent></Select></div>
      <div class="min-w-0"><p class="mb-1 text-xs text-gray-500">{{ t("selfRecords.logical") }}</p><Select :model-value="String(filters.logical_model_id ?? 'ALL')" @update:model-value="chooseLogical(String($event))"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t("selfRecords.all") }}</SelectItem><SelectItem v-if="filters.logical_model_id && !logicalOptions.some((item) => String(item.id) === String(filters.logical_model_id))" :value="String(filters.logical_model_id)">{{ linkedModelLabel }}</SelectItem><SelectItem v-for="item in logicalOptions" :key="`${item.id}:${item.name}`" :value="String(item.id)">{{ item.name }}</SelectItem></SelectContent></Select></div>
    </div>
    <div class="flex flex-wrap items-center gap-2 border-b border-gray-100 pb-4"><Input v-model="optionSearch" class="w-full sm:w-60" maxlength="100" :placeholder="t('selfRecords.searchModels')" @keydown.enter="loadOptions(true)" /><Button variant="outline" size="sm" :disabled="optionsLoading" @click="loadOptions(true)">{{ t("selfRecords.search") }}</Button><Button v-if="hasMoreOptions" variant="ghost" size="sm" :disabled="optionsLoading" @click="loadOptions(false)">{{ t("selfRecords.moreModels") }}</Button><Button variant="outline" size="sm" @click="openAdvanced">{{ t("selfRecords.advanced") }}</Button><Button variant="ghost" size="sm" @click="reset">{{ t("selfRecords.reset") }}</Button></div>
    <SelfErrorNotice v-if="optionError" context="query" :reason="optionReason" :title="t('selfRecords.optionsFailed')" retry-read @retry="loadOptions(true)" />
    <div v-if="filters.api_key_id || filters.operation || filters.received_at_from !== undefined || filters.received_at_to !== undefined" class="flex flex-wrap items-center gap-2 text-xs text-gray-500" data-statistics-record-filters><span v-if="filters.api_key_id">{{ t("selfRecords.key") }}: {{ linkedKeyLabel }}</span><span v-if="filters.operation">{{ t(`selfRecords.operationValue.${filters.operation}`) }}</span><span v-if="filters.received_at_from !== undefined || filters.received_at_to !== undefined">{{ t("selfRecords.linkedPeriod") }}: {{ filters.received_at_from === undefined ? "" : formatTimestamp(filters.received_at_from, locale) }} → {{ filters.received_at_to === undefined ? "" : formatTimestamp(filters.received_at_to, locale) }}</span><Button variant="ghost" size="sm" @click="reset">{{ t("selfRecords.reset") }}</Button></div>
    <SelfErrorNotice v-if="error" context="query" :reason="listReason" :title="t('selfRecords.loadFailed')" retry-read @retry="load" />
    <p v-if="loading" role="status" class="py-8 text-center text-sm text-gray-500">{{ t("common.loading") }}</p>
    <template v-else-if="result">
      <p v-if="result.total === 0" class="py-12 text-center text-sm text-gray-500">{{ t("selfRecords.empty") }}</p>
      <div v-else class="space-y-3">
        <div class="space-y-2 md:hidden"><Button variant="outline" v-for="record in result.items" :key="record.request_id" :data-self-record-id="record.request_id" type="button" data-self-record-item class="w-full min-w-0 rounded-md border border-gray-200 bg-white h-auto flex-col items-stretch whitespace-normal p-3 text-left" @click="openDetail(record)"><span class="flex flex-wrap items-center justify-between gap-2"><span class="min-w-0 break-words text-sm font-medium">{{ record.requested_model_name }}</span><Badge :variant="record.status === 'SUCCESS' ? 'secondary' : 'outline'">{{ t(`selfRecords.statusValue.${record.status}`) }}</Badge></span><span class="mt-2 block break-words text-xs text-gray-500">{{ record.key_name }} · <span class="font-mono">{{ record.key_mask }}</span></span><span class="mt-2 block text-xs text-gray-500">{{ operationLabel(record.operation) }} · {{ protocolLabel(record.downstream_protocol) }}</span><span class="mt-2 flex justify-between gap-3 text-xs"><span>{{ usage(record) }} · {{ timing(record) }}</span><span class="text-right">{{ debit(record) }}</span></span><span class="mt-2 block text-xs text-gray-500">{{ formatTimestamp(record.received_at, locale) }}</span></Button></div>
        <div class="hidden md:block"><Table scroll><TableHeader><TableRow><TableHead>{{ t("selfRecords.model") }}</TableHead><TableHead>{{ t("selfRecords.operation") }}</TableHead><TableHead>{{ t("selfRecords.status") }}</TableHead><TableHead>{{ t("selfRecords.tokens") }}</TableHead><TableHead>{{ t("selfRecords.duration") }}</TableHead><TableHead>{{ t("selfRecords.debit") }}</TableHead><TableHead>{{ t("selfRecords.time") }}</TableHead></TableRow></TableHeader><TableBody><TableRow v-for="record in result.items" :key="record.request_id" :data-self-record-id="record.request_id" class="cursor-pointer" tabindex="0" @click="openDetail(record)" @keydown.enter="openDetail(record)" @keydown.space.prevent="openDetail(record)"><TableCell class="max-w-56 break-words font-medium">{{ record.requested_model_name }}<p class="mt-1 text-xs font-normal text-gray-500">{{ record.key_name }}</p><p class="mt-1 break-all font-mono text-xs font-normal text-gray-500">{{ record.key_mask }}</p></TableCell><TableCell>{{ operationLabel(record.operation) }}</TableCell><TableCell><Badge :variant="record.status === 'SUCCESS' ? 'secondary' : 'outline'">{{ t(`selfRecords.statusValue.${record.status}`) }}</Badge></TableCell><TableCell class="whitespace-nowrap font-mono text-xs">{{ usage(record) }}</TableCell><TableCell class="whitespace-nowrap text-xs">{{ timing(record) }}</TableCell><TableCell class="whitespace-nowrap font-mono text-xs">{{ debit(record) }}</TableCell><TableCell class="whitespace-nowrap text-xs">{{ formatTimestamp(record.received_at, locale) }}</TableCell></TableRow></TableBody></Table></div>
        <div class="flex items-center justify-between gap-3 border-t border-gray-100 pt-3 text-sm"><span class="text-gray-500">{{ t("selfRecords.pageCount", { page, total: result.total }) }}</span><div class="flex gap-2"><Button variant="outline" size="sm" :disabled="page <= 1" @click="go(page - 1)">{{ t("selfRecords.previous") }}</Button><Button variant="outline" size="sm" :disabled="!result.next_cursor" @click="go(page + 1)">{{ t("selfRecords.next") }}</Button></div></div>
      </div>
    </template>
    <Sheet :open="advancedOpen" @update:open="advancedOpen = $event"><SheetContent side="right" class="w-full gap-0 overflow-hidden p-0 sm:max-w-lg"><SheetHeader class="border-b border-gray-100 px-4 py-4"><SheetTitle>{{ t("selfRecords.advanced") }}</SheetTitle></SheetHeader><div class="min-h-0 flex-1 space-y-4 overflow-y-auto p-4"><div><p class="mb-1 text-xs text-gray-500">{{ t("selfRecords.operation") }}</p><Select v-model="draftOperation"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t("selfRecords.all") }}</SelectItem><SelectItem v-for="value in RECORD_OPERATIONS" :key="value" :value="value">{{ t(`selfRecords.operationValue.${value}`) }}</SelectItem></SelectContent></Select></div><div><p class="mb-1 text-xs text-gray-500">{{ t("selfRecords.protocol") }}</p><Select v-model="draftProtocol"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t("selfRecords.all") }}</SelectItem><SelectItem v-for="value in RECORD_PROTOCOLS" :key="value" :value="value">{{ t(`selfRecords.protocolValue.${value}`) }}</SelectItem></SelectContent></Select></div><div><label for="self-record-from" class="mb-1 block text-xs text-gray-500">{{ t("selfRecords.from") }}</label><Input id="self-record-from" v-model="draftFrom" type="datetime-local" step="0.001" /></div><div><label for="self-record-to" class="mb-1 block text-xs text-gray-500">{{ t("selfRecords.toExclusive") }}</label><Input id="self-record-to" v-model="draftTo" type="datetime-local" step="0.001" /></div><p v-if="advancedError" role="alert" class="text-sm text-red-700">{{ t("selfRecords.invalidTime") }}</p><Button class="w-full" @click="applyAdvanced">{{ t("selfRecords.apply") }}</Button></div></SheetContent></Sheet>
    <Sheet :open="Boolean(selectedId)" @update:open="(open) => { if (!open) dismissDetail(); }"><SheetContent side="right" class="w-full gap-0 overflow-hidden p-0 sm:max-w-2xl"><SheetHeader class="border-b border-gray-100 px-4 py-4"><SheetTitle>{{ t("selfRecords.detail") }}</SheetTitle></SheetHeader><div class="min-h-0 flex-1 space-y-5 overflow-y-auto p-4 sm:p-6"><p v-if="detailLoading" role="status" class="text-sm text-gray-500">{{ t("common.loading") }}</p><SelfErrorNotice v-else-if="detailUnavailable" context="query" reason="NOT_FOUND" :title="t('selfRecords.unavailable')" /><SelfErrorNotice v-else-if="detailError" context="query" :reason="detailReason" :title="t('selfRecords.detailFailed')" retry-read @retry="loadDetail" /><template v-else-if="detail"><dl class="grid gap-3 text-sm sm:grid-cols-2"><div><dt class="text-xs text-gray-500">{{ t("selfRecords.requestId") }}</dt><dd class="break-all font-mono text-xs">{{ detail.summary.request_id }}</dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.key") }}</dt><dd class="break-words" data-self-record-key>{{ detail.summary.key_name }}<p class="mt-1 break-all font-mono text-xs">{{ detail.summary.key_mask }}</p></dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.model") }}</dt><dd class="break-words">{{ detail.summary.requested_model_name }}</dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.physical") }}</dt><dd class="break-words">{{ detail.summary.physical_model_name ?? t("selfRecords.unknown") }}</dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.status") }}</dt><dd>{{ t(`selfRecords.statusValue.${detail.summary.status}`) }}</dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.source") }}</dt><dd>{{ t(`selfRecords.sourceValue.${detail.summary.request_source}`) }}</dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.time") }}</dt><dd>{{ formatTimestamp(detail.summary.received_at, locale) }}</dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.duration") }}</dt><dd>{{ timing(detail.summary) }}</dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.debit") }}</dt><dd>{{ debit(detail.summary) }}</dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.tokens") }}</dt><dd>{{ usage(detail.summary) }}</dd></div></dl><SelfErrorNotice v-if="detail.summary.error" context="history" :history="detail.summary.error" :request-id="detail.summary.request_id" /><SensitiveContentSummary :summary="detail.sensitive_content" /><WalletPricingComponents :billing="detail.billing" /></template></div></SheetContent></Sheet>
  </div></div>
</template>
