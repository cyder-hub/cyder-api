<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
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
import type { SelfRecordDetail, SelfRecordOption, SelfRecordPage, SelfRecordSummary } from "@/services/types/selfRecords";
import { formatTimestamp } from "@/utils/datetime";
import { RECORD_OPERATIONS, RECORD_PROTOCOLS, RECORD_STATUSES, recordConsumptionText, recordOptionLabel, recordTimeBounds, type SelfRecordFilters } from "./recordState";

const { t, locale } = useAppI18n();
const filters = ref<SelfRecordFilters>({});
const cursors = ref<(string | null)[]>([null]);
const loadedPages = ref<SelfRecordPage[]>([]);
const page = ref(1);
const result = ref<SelfRecordPage | null>(null);
const loading = ref(true);
const error = ref(false);
const options = ref<SelfRecordOption[]>([]);
const selectedPhysical = ref<SelfRecordOption | null>(null);
const selectedLogical = ref<SelfRecordOption | null>(null);
const optionTotal = ref(0);
const optionSearch = ref("");
const optionError = ref(false);
const optionsLoading = ref(false);
const advancedOpen = ref(false);
const draftOperation = ref("ALL");
const draftProtocol = ref("ALL");
const draftFrom = ref("");
const draftTo = ref("");
const advancedError = ref(false);
const selectedId = ref("");
const detail = ref<SelfRecordDetail | null>(null);
const detailLoading = ref(false);
const detailError = ref(false);
let listRequest: AbortController | null = null;
let optionRequest: AbortController | null = null;
let detailRequest: AbortController | null = null;

function visibleOptions(kind: SelfRecordOption["kind"], selected: SelfRecordOption | null): SelfRecordOption[] {
  const byId = new Map<number, SelfRecordOption>();
  for (const item of options.value) if (item.kind === kind && !byId.has(item.id)) byId.set(item.id, item);
  if (selected) byId.set(selected.id, selected);
  return [...byId.values()];
}
const physicalOptions = computed(() => visibleOptions("PHYSICAL", selectedPhysical.value));
const logicalOptions = computed(() => visibleOptions("LOGICAL", selectedLogical.value));
const hasMoreOptions = computed(() => options.value.length < optionTotal.value);

async function load(): Promise<void> {
  if (accountVerificationState().pending) return;
  listRequest?.abort();
  const current = new AbortController();
  listRequest = current;
  loading.value = true;
  error.value = false;
  try {
    const data = await listSelfRecords(filters.value, cursors.value[page.value - 1] ?? null, current.signal);
    if (current.signal.aborted || listRequest !== current) return;
    result.value = data;
    loadedPages.value[page.value - 1] = data;
    cursors.value[page.value] = data.next_cursor;
  } catch {
    if (!current.signal.aborted && listRequest === current) error.value = true;
  } finally {
    if (listRequest === current) { loading.value = false; listRequest = null; }
  }
}

async function loadOptions(reset: boolean): Promise<void> {
  optionRequest?.abort();
  const current = new AbortController();
  optionRequest = current;
  optionsLoading.value = true;
  optionError.value = false;
  const offset = reset ? 0 : options.value.length;
  try {
    const data = await listSelfRecordOptions(optionSearch.value.trim(), offset, current.signal);
    if (current.signal.aborted || optionRequest !== current) return;
    options.value = reset ? data.items : [...options.value, ...data.items];
    optionTotal.value = data.total;
  } catch {
    if (!current.signal.aborted && optionRequest === current) optionError.value = true;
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
function chooseModel(value: string): void {
  selectedPhysical.value = physicalOptions.value.find((item) => String(item.id) === value) ?? null;
  changeFilters({ ...filters.value, model_id: value === "ALL" ? undefined : Number(value) });
}
function chooseLogical(value: string): void {
  selectedLogical.value = logicalOptions.value.find((item) => String(item.id) === value) ?? null;
  changeFilters({ ...filters.value, logical_model_id: value === "ALL" ? undefined : Number(value) });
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
  return value.toISOString().slice(0, 16);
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
    error.value = false;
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
  detailError.value = false;
  try {
    const data = await getSelfRecordDetail(selectedId.value, current.signal);
    if (!current.signal.aborted && detailRequest === current) detail.value = data;
  } catch {
    if (!current.signal.aborted && detailRequest === current) detailError.value = true;
  } finally {
    if (detailRequest === current) { detailLoading.value = false; detailRequest = null; }
  }
}
function closeDetail(): void { detailRequest?.abort(); selectedId.value = ""; detail.value = null; }
function clearScope(): void {
  listRequest?.abort(); optionRequest?.abort(); closeDetail();
  filters.value = {}; cursors.value = [null]; loadedPages.value = []; page.value = 1;
  result.value = null; options.value = []; optionTotal.value = 0;
  selectedPhysical.value = null; selectedLogical.value = null;
  advancedOpen.value = false;
}
const stopScope = onAccountScopeChange(clearScope);
const stopVerification = onAccountVerificationChange((state) => {
  if (state.pending) clearScope();
  else { void load(); void loadOptions(true); }
});
onMounted(() => { if (!accountVerificationState().pending) { void load(); void loadOptions(true); } });
onBeforeUnmount(() => { stopScope(); stopVerification(); clearScope(); });

function usage(record: SelfRecordSummary): string {
  const input = record.usage.known_input_tokens;
  const output = record.usage.known_output_tokens;
  return input === null && output === null ? t("selfRecords.unknown")
    : `${input === null ? "?" : input} / ${output === null ? "?" : output}`;
}
function debit(record: SelfRecordSummary): string {
  const value = recordConsumptionText(record.consumption);
  return value === record.consumption.state ? t(`selfRecords.consumption.${value}`) : value;
}
</script>

<template>
  <div class="app-page"><div class="app-page-shell space-y-4" data-self-records>
    <div class="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
      <div class="min-w-0"><p class="mb-1 text-xs text-gray-500">{{ t("selfRecords.model") }}</p><Select :model-value="String(filters.model_id ?? 'ALL')" @update:model-value="chooseModel(String($event))"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t("selfRecords.all") }}</SelectItem><SelectItem v-for="item in physicalOptions" :key="`${item.id}:${item.name}:${item.provider_name}`" :value="String(item.id)">{{ recordOptionLabel(item) }}</SelectItem></SelectContent></Select></div>
      <div class="min-w-0"><p class="mb-1 text-xs text-gray-500">{{ t("selfRecords.status") }}</p><Select :model-value="filters.status ?? 'ALL'" @update:model-value="chooseStatus(String($event))"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t("selfRecords.all") }}</SelectItem><SelectItem v-for="value in RECORD_STATUSES" :key="value" :value="value">{{ t(`selfRecords.statusValue.${value}`) }}</SelectItem></SelectContent></Select></div>
      <div class="min-w-0"><p class="mb-1 text-xs text-gray-500">{{ t("selfRecords.source") }}</p><Select :model-value="filters.request_source ?? 'ALL'" @update:model-value="chooseSource(String($event))"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t("selfRecords.all") }}</SelectItem><SelectItem value="STANDARD">{{ t("selfRecords.sourceValue.STANDARD") }}</SelectItem><SelectItem value="ADMIN_DIAGNOSTIC">{{ t("selfRecords.sourceValue.ADMIN_DIAGNOSTIC") }}</SelectItem></SelectContent></Select></div>
      <div class="min-w-0"><p class="mb-1 text-xs text-gray-500">{{ t("selfRecords.logical") }}</p><Select :model-value="String(filters.logical_model_id ?? 'ALL')" @update:model-value="chooseLogical(String($event))"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t("selfRecords.all") }}</SelectItem><SelectItem v-for="item in logicalOptions" :key="`${item.id}:${item.name}`" :value="String(item.id)">{{ item.name }}</SelectItem></SelectContent></Select></div>
    </div>
    <div class="flex flex-wrap items-center gap-2 border-b border-gray-100 pb-4"><Input v-model="optionSearch" class="w-full sm:w-60" maxlength="100" :placeholder="t('selfRecords.searchModels')" @keydown.enter="loadOptions(true)" /><Button variant="outline" size="sm" :disabled="optionsLoading" @click="loadOptions(true)">{{ t("selfRecords.search") }}</Button><Button v-if="hasMoreOptions" variant="ghost" size="sm" :disabled="optionsLoading" @click="loadOptions(false)">{{ t("selfRecords.moreModels") }}</Button><Button variant="outline" size="sm" @click="openAdvanced">{{ t("selfRecords.advanced") }}</Button><Button variant="ghost" size="sm" @click="reset">{{ t("selfRecords.reset") }}</Button><span v-if="optionError" role="alert" class="text-xs text-red-700">{{ t("selfRecords.optionsFailed") }}</span></div>
    <div v-if="error" role="alert" class="flex flex-wrap items-center justify-between gap-3 rounded-md border border-red-200 bg-red-50 p-3 text-sm text-red-700"><span>{{ t("selfRecords.loadFailed") }}</span><Button variant="outline" size="sm" @click="load">{{ t("common.retry") }}</Button></div>
    <p v-if="loading" role="status" class="py-8 text-center text-sm text-gray-500">{{ t("common.loading") }}</p>
    <template v-else-if="result">
      <p v-if="result.total === 0" class="py-12 text-center text-sm text-gray-500">{{ t("selfRecords.empty") }}</p>
      <div v-else class="space-y-3">
        <div class="space-y-2 md:hidden"><button v-for="record in result.items" :key="record.request_id" type="button" data-self-record-item class="w-full min-w-0 rounded-md border border-gray-200 bg-white p-3 text-left" @click="openDetail(record)"><span class="flex flex-wrap items-center justify-between gap-2"><span class="min-w-0 break-words text-sm font-medium">{{ record.requested_model_name }}</span><Badge :variant="record.status === 'SUCCESS' ? 'secondary' : 'outline'">{{ t(`selfRecords.statusValue.${record.status}`) }}</Badge></span><span class="mt-2 block text-xs text-gray-500">{{ record.operation }} · {{ record.downstream_protocol }}</span><span class="mt-2 flex justify-between gap-3 text-xs"><span>{{ usage(record) }} · {{ record.total_duration_ms }} ms</span><span class="text-right">{{ debit(record) }}</span></span><span class="mt-2 block text-xs text-gray-500">{{ formatTimestamp(record.received_at, locale) }}</span></button></div>
        <div class="hidden md:block"><Table scroll><TableHeader><TableRow><TableHead>{{ t("selfRecords.model") }}</TableHead><TableHead>{{ t("selfRecords.operation") }}</TableHead><TableHead>{{ t("selfRecords.status") }}</TableHead><TableHead>{{ t("selfRecords.tokens") }}</TableHead><TableHead>{{ t("selfRecords.duration") }}</TableHead><TableHead>{{ t("selfRecords.debit") }}</TableHead><TableHead>{{ t("selfRecords.time") }}</TableHead></TableRow></TableHeader><TableBody><TableRow v-for="record in result.items" :key="record.request_id" class="cursor-pointer" tabindex="0" @click="openDetail(record)" @keydown.enter="openDetail(record)" @keydown.space.prevent="openDetail(record)"><TableCell class="max-w-56 break-words font-medium">{{ record.requested_model_name }}</TableCell><TableCell>{{ record.operation }}</TableCell><TableCell><Badge :variant="record.status === 'SUCCESS' ? 'secondary' : 'outline'">{{ t(`selfRecords.statusValue.${record.status}`) }}</Badge></TableCell><TableCell class="whitespace-nowrap font-mono text-xs">{{ usage(record) }}</TableCell><TableCell class="whitespace-nowrap text-xs">{{ record.total_duration_ms }} ms</TableCell><TableCell class="whitespace-nowrap font-mono text-xs">{{ debit(record) }}</TableCell><TableCell class="whitespace-nowrap text-xs">{{ formatTimestamp(record.received_at, locale) }}</TableCell></TableRow></TableBody></Table></div>
        <div class="flex items-center justify-between gap-3 border-t border-gray-100 pt-3 text-sm"><span class="text-gray-500">{{ t("selfRecords.pageCount", { page, total: result.total }) }}</span><div class="flex gap-2"><Button variant="outline" size="sm" :disabled="page <= 1" @click="go(page - 1)">{{ t("selfRecords.previous") }}</Button><Button variant="outline" size="sm" :disabled="!result.next_cursor" @click="go(page + 1)">{{ t("selfRecords.next") }}</Button></div></div>
      </div>
    </template>
    <Sheet :open="advancedOpen" @update:open="advancedOpen = $event"><SheetContent side="right" class="w-full gap-0 overflow-hidden p-0 sm:max-w-lg"><SheetHeader class="border-b border-gray-100 px-4 py-4"><SheetTitle>{{ t("selfRecords.advanced") }}</SheetTitle></SheetHeader><div class="min-h-0 flex-1 space-y-4 overflow-y-auto p-4"><div><p class="mb-1 text-xs text-gray-500">{{ t("selfRecords.operation") }}</p><Select v-model="draftOperation"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t("selfRecords.all") }}</SelectItem><SelectItem v-for="value in RECORD_OPERATIONS" :key="value" :value="value">{{ value }}</SelectItem></SelectContent></Select></div><div><p class="mb-1 text-xs text-gray-500">{{ t("selfRecords.protocol") }}</p><Select v-model="draftProtocol"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t("selfRecords.all") }}</SelectItem><SelectItem v-for="value in RECORD_PROTOCOLS" :key="value" :value="value">{{ value }}</SelectItem></SelectContent></Select></div><div><label for="self-record-from" class="mb-1 block text-xs text-gray-500">{{ t("selfRecords.from") }}</label><Input id="self-record-from" v-model="draftFrom" type="datetime-local" /></div><div><label for="self-record-to" class="mb-1 block text-xs text-gray-500">{{ t("selfRecords.toExclusive") }}</label><Input id="self-record-to" v-model="draftTo" type="datetime-local" /></div><p v-if="advancedError" role="alert" class="text-sm text-red-700">{{ t("selfRecords.invalidTime") }}</p><Button class="w-full" @click="applyAdvanced">{{ t("selfRecords.apply") }}</Button></div></SheetContent></Sheet>
    <Sheet :open="Boolean(selectedId)" @update:open="(open) => { if (!open) closeDetail(); }"><SheetContent side="right" class="w-full gap-0 overflow-hidden p-0 sm:max-w-2xl"><SheetHeader class="border-b border-gray-100 px-4 py-4"><SheetTitle>{{ t("selfRecords.detail") }}</SheetTitle></SheetHeader><div class="min-h-0 flex-1 space-y-5 overflow-y-auto p-4 sm:p-6"><p v-if="detailLoading" role="status" class="text-sm text-gray-500">{{ t("common.loading") }}</p><div v-else-if="detailError" role="alert" class="space-y-2 text-sm text-red-700"><p>{{ t("selfRecords.detailFailed") }}</p><Button variant="outline" size="sm" @click="loadDetail">{{ t("common.retry") }}</Button></div><template v-else-if="detail"><dl class="grid gap-3 text-sm sm:grid-cols-2"><div><dt class="text-xs text-gray-500">{{ t("selfRecords.requestId") }}</dt><dd class="break-all font-mono text-xs">{{ detail.summary.request_id }}</dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.key") }}</dt><dd class="break-words">{{ detail.summary.key_name }}</dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.model") }}</dt><dd class="break-words">{{ detail.summary.requested_model_name }}</dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.physical") }}</dt><dd class="break-words">{{ detail.summary.physical_model_name ?? t("selfRecords.unknown") }}</dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.status") }}</dt><dd>{{ t(`selfRecords.statusValue.${detail.summary.status}`) }}</dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.source") }}</dt><dd>{{ t(`selfRecords.sourceValue.${detail.summary.request_source}`) }}</dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.time") }}</dt><dd>{{ formatTimestamp(detail.summary.received_at, locale) }}</dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.duration") }}</dt><dd>{{ detail.summary.total_duration_ms }} ms</dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.debit") }}</dt><dd>{{ debit(detail.summary) }}</dd></div><div><dt class="text-xs text-gray-500">{{ t("selfRecords.tokens") }}</dt><dd>{{ usage(detail.summary) }}</dd></div></dl><p v-if="detail.summary.error" class="rounded-md bg-red-50 p-3 text-sm text-red-700">{{ detail.summary.error.description }}</p><SensitiveContentSummary :summary="detail.sensitive_content" /><section><h3 class="text-sm font-semibold">{{ t("selfRecords.quantities") }}</h3><p v-if="!detail.usage_quantities.length" class="mt-2 text-sm text-gray-500">{{ t("selfRecords.noEvidence") }}</p><div v-for="(quantity, index) in detail.usage_quantities" :key="index" class="flex flex-wrap justify-between gap-2 border-b border-gray-100 py-2 text-xs"><span class="break-words">{{ quantity.measure }} · {{ quantity.direction }} · {{ quantity.modality }} · {{ quantity.cache_kind }} · {{ quantity.purpose }}</span><span class="font-mono">{{ quantity.availability === 'KNOWN' ? quantity.quantity : quantity.availability }}</span></div></section><section><h3 class="text-sm font-semibold">{{ t("selfRecords.valuation") }}</h3><p class="mt-1 text-xs text-gray-500">{{ t("selfRecords.valuationNote") }}</p><p v-if="!detail.valuation_lines.length" class="mt-2 text-sm text-gray-500">{{ t("selfRecords.noEvidence") }}</p><div v-for="(line, index) in detail.valuation_lines" :key="index" class="border-b border-gray-100 py-2 text-xs"><div class="flex flex-wrap justify-between gap-2"><span>{{ line.selector_kind }} · {{ line.measure ?? line.modality ?? t("selfRecords.unknown") }}</span><span class="font-mono">{{ line.currency }} {{ line.amount }}</span></div><p class="mt-1 text-gray-500">{{ t("selfRecords.unitPrice", { quantity: line.pricing_quantity, currency: line.currency, price: line.unit_amount }) }}</p></div></section></template></div></SheetContent></Sheet>
  </div></div>
</template>
