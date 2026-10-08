<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from "vue";
import { RouterLink, useRoute, useRouter } from "vue-router";
import { SlidersHorizontal } from "lucide-vue-next";
import { useMediaQuery } from "@vueuse/core";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Skeleton } from "@/components/ui/skeleton";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet";
import { Table, TableBody, TableCell, TableEmpty, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Pagination, PaginationContent, PaginationNext, PaginationPrevious } from "@/components/ui/pagination";
import { useAppI18n, resolveIntlLocale } from "@/i18n";
import { currentAccountSubject, onAccountScopeChange } from "@/services/accountScope";
import { RouteName } from "@/router/route-names";
import { getOperationAudit, getOperationAuditOptions, listOperationAudit } from "@/services/operationAudit";
import type { OperationAuditFilters } from "@/services/types/operationAudit";
import OperationAuditFilter from "./OperationAuditFilter.vue";
import { createOperationAuditState } from "./operationAuditState";
import { auditRouteQuery, auditTimeRange, formatAuditTime, localAuditTime, operationLabel, operationSummaryFields, operationTargetLocation, parseAuditRoute, phaseMeaning, targetLabel } from "./operationAuditPresentation";

const { t, locale } = useAppI18n();
const route = useRoute(), router = useRouter();
const state = createOperationAuditState({ list: listOperationAudit, options: getOperationAuditOptions, detail: getOperationAudit });
const { filters, page, options, detail, selectedId, loading, optionsLoading, detailLoading, error, optionsError, detailError, pageIndex, canNext, canPrevious } = state;
const intlLocale = computed(() => resolveIntlLocale(locale.value));
const formatTime = (value: number) => formatAuditTime(value, intlLocale.value);
const timezone = Intl.DateTimeFormat().resolvedOptions().timeZone;
const desktop = useMediaQuery("(min-width: 768px)");
const fromDraft = ref(""), toDraft = ref(""), timeError = ref(false);
const kindChoices = computed(() => options.value.kinds.map(value => ({ value, label: operationLabel("kinds", value, t) })));
const actorChoices = computed(() => options.value.actors.map(actor => ({ value: String(actor.user_id), label: `${actor.username} #${actor.user_id}` })));
const targetChoices = computed(() => options.value.targets.map(option => ({ value: option.value, label: targetLabel(option.target, t) })));
const phaseChoices = computed(() => options.value.phases.map(value => ({ value, label: operationLabel("phases", value, t) })));
const resultChoices = computed(() => options.value.results.map(value => ({ value, label: operationLabel("results", value, t) })));
const record = computed(() => detail.value?.record);
const summaryFields = computed(() => record.value ? operationSummaryFields(record.value.summary, t, intlLocale.value) : []);
const targetLocation = computed(() => record.value ? operationTargetLocation(record.value, currentAccountSubject()) : null);
const requestId = computed(() => record.value?.links.request_id ?? [...(record.value?.stages ?? [])].reverse().find(stage => stage.request_id)?.request_id ?? null);
let signature = "";
let rangeSignature = "";
watch(() => route.query, query => {
  const parsed = parseAuditRoute(query);
  const nextSignature = JSON.stringify(parsed.filters);
  if (signature !== nextSignature) {
    signature = nextSignature;
    const nextRangeSignature = JSON.stringify([parsed.filters.from_ms, parsed.filters.to_ms]);
    if (nextRangeSignature !== rangeSignature) {
      rangeSignature = nextRangeSignature;
      fromDraft.value = localAuditTime(parsed.filters.from_ms); toDraft.value = localAuditTime(parsed.filters.to_ms); timeError.value = false;
    }
    void state.applyFilters(parsed.filters);
  }
  if (parsed.selectedId !== undefined && parsed.selectedId !== selectedId.value) void state.openDetail(parsed.selectedId);
  else if (parsed.selectedId === undefined) state.closeDetail();
}, { immediate: true });
function setFilters(next: OperationAuditFilters) { void router.replace({ query: auditRouteQuery(next) }); }
function selectFilter(key: "kind" | "actor_user_id" | "target" | "phase" | "result", value: string) {
  const next = { ...filters.value }; delete next[key];
  if (value) Object.assign(next, { [key]: key === "actor_user_id" ? Number(value) : value });
  setFilters(next);
}
function applyTime() {
  const range = auditTimeRange(fromDraft.value, toDraft.value); timeError.value = range === null;
  if (range) setFilters({ ...filters.value, ...range });
}
function resetFilters() {
  fromDraft.value = toDraft.value = ""; timeError.value = false;
  if (signature === JSON.stringify({})) void state.applyFilters({});
  setFilters({});
}
function openDetail(id: number) { void router.replace({ query: auditRouteQuery(filters.value, id) }); }
function closeDetail() { state.closeDetail(); void router.replace({ query: auditRouteQuery(filters.value) }); }
function showChildren(id: number) { setFilters({ parent_operation_id: id }); }
const stopScope = onAccountScopeChange(() => {
  fromDraft.value = toDraft.value = ""; timeError.value = false;
  // Remove the old account's shareable query as well as the in-memory page state.
  if (route.name === RouteName.OperationAudit) void router.replace({ query: {} });
});
onUnmounted(() => { stopScope(); state.dispose(); });
</script>

<template>
  <CrudPageLayout :title="t('operationAudit.title')" :help="t('operationAudit.help')" :loading="loading" :error="error ? t('operationAudit.error') : null" state-mode="inline">
    <div class="flex min-w-0 flex-col gap-4" data-operation-audit>
      <p class="text-sm text-muted-foreground">{{ t('operationAudit.scope') }}</p>
      <div class="grid min-w-0 grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-4">
        <OperationAuditFilter id="audit-kind" :label="t('operationAudit.kind')" :all-label="t('operationAudit.all')" :value="filters.kind ?? ''" :options="kindChoices" :disabled="optionsLoading" @change="selectFilter('kind', $event)" />
        <OperationAuditFilter id="audit-actor" :label="t('operationAudit.actor')" :all-label="t('operationAudit.all')" :value="String(filters.actor_user_id ?? '')" :options="actorChoices" :disabled="optionsLoading" @change="selectFilter('actor_user_id', $event)" />
        <OperationAuditFilter id="audit-target" :label="t('operationAudit.target')" :all-label="t('operationAudit.all')" :value="filters.target ?? ''" :options="targetChoices" :disabled="optionsLoading" @change="selectFilter('target', $event)" />
        <OperationAuditFilter id="audit-phase" :label="t('operationAudit.phase')" :all-label="t('operationAudit.all')" :value="filters.phase ?? ''" :options="phaseChoices" :disabled="optionsLoading" @change="selectFilter('phase', $event)" />
      </div>
      <div class="flex flex-wrap items-center gap-2">
        <Popover><PopoverTrigger as-child><Button variant="outline" id="audit-more"><SlidersHorizontal data-icon="inline-start" />{{ t('operationAudit.more') }}</Button></PopoverTrigger>
          <PopoverContent align="start" class="flex w-[min(24rem,calc(100vw-2rem))] flex-col gap-4">
            <OperationAuditFilter id="audit-result" :label="t('operationAudit.result')" :all-label="t('operationAudit.all')" :value="filters.result ?? ''" :options="resultChoices" :disabled="optionsLoading" @change="selectFilter('result', $event)" />
            <div class="flex flex-col gap-2"><Label for="audit-from">{{ t('operationAudit.from') }}</Label><Input id="audit-from" v-model="fromDraft" type="datetime-local" step="1" class="min-w-0" /></div>
            <div class="flex flex-col gap-2"><Label for="audit-to">{{ t('operationAudit.to') }}</Label><Input id="audit-to" v-model="toDraft" type="datetime-local" step="1" class="min-w-0" /></div>
            <p class="text-xs text-muted-foreground">{{ t('operationAudit.timezone', { zone: timezone }) }}</p>
            <p v-if="timeError" class="text-sm text-destructive" role="alert">{{ t('operationAudit.invalidTime') }}</p>
            <Button id="audit-apply-time" @click="applyTime">{{ t('operationAudit.apply') }}</Button>
          </PopoverContent>
        </Popover>
        <Button variant="ghost" data-audit-clear @click="resetFilters">{{ t('operationAudit.reset') }}</Button>
      </div>
      <p v-if="filters.parent_operation_id" class="break-words text-sm" data-audit-association>{{ t('operationAudit.parentFilter', { id: filters.parent_operation_id }) }}</p>
      <p v-if="filters.request_id" class="break-all text-sm" data-audit-association>{{ t('operationAudit.requestFilter', { id: filters.request_id }) }}</p>
      <div v-if="filters.from_ms !== undefined || filters.to_ms !== undefined" class="flex flex-wrap gap-3 text-sm text-muted-foreground"><span v-if="filters.from_ms !== undefined">{{ t('operationAudit.from') }} {{ formatTime(filters.from_ms) }}</span><span v-if="filters.to_ms !== undefined">{{ t('operationAudit.to') }} {{ formatTime(filters.to_ms) }}</span></div>
      <div v-if="optionsError" class="flex flex-wrap items-center gap-2 text-sm" role="alert"><p>{{ t('operationAudit.optionsError') }}</p><Button variant="outline" size="sm" @click="state.loadOptions">{{ t('operationAudit.retryOptions') }}</Button></div>
      <p v-if="options.actors_truncated || options.targets_truncated" class="text-sm text-muted-foreground">{{ t('operationAudit.truncated') }}</p>
      <template v-if="!loading && !error">
        <div class="min-w-0 overflow-hidden rounded-lg border">
          <Table class="w-full table-fixed">
            <TableHeader><TableRow><TableHead class="hidden w-40 md:table-cell">{{ t('operationAudit.time') }}</TableHead><TableHead class="w-[48%] md:w-auto">{{ t('operationAudit.kind') }}</TableHead><TableHead class="hidden w-40 lg:table-cell">{{ t('operationAudit.actor') }}</TableHead><TableHead>{{ t('operationAudit.phase') }}</TableHead><TableHead class="w-20"><span class="sr-only">{{ t('operationAudit.detail') }}</span></TableHead></TableRow></TableHeader>
            <TableBody>
              <TableEmpty v-if="page.items.length === 0" :colspan="5" class="whitespace-normal"><p data-audit-empty>{{ t('operationAudit.empty') }}</p></TableEmpty>
              <TableRow v-for="item in page.items" :key="item.id" :data-audit-id="item.id">
                <TableCell class="hidden whitespace-normal text-muted-foreground md:table-cell">{{ formatTime(item.occurred_at) }}</TableCell>
                <TableCell class="space-y-1 whitespace-normal"><p class="break-words font-medium">{{ operationLabel('kinds', item.kind, t) }}</p><p class="break-words text-xs text-muted-foreground">{{ targetLabel(item.target, t) }}</p><p class="break-all text-xs text-muted-foreground lg:hidden">{{ item.actor.identity.username }}</p><p class="text-xs text-muted-foreground md:hidden">{{ formatTime(item.occurred_at) }}</p></TableCell>
                <TableCell class="hidden whitespace-normal lg:table-cell"><p class="break-all">{{ item.actor.identity.username }}</p><p class="text-xs text-muted-foreground">{{ operationLabel('roles', item.actor.role, t) }}</p></TableCell>
                <TableCell class="whitespace-normal"><Badge variant="secondary" class="whitespace-normal">{{ operationLabel('phases', item.stages.at(-1)?.phase ?? '', t) }}</Badge><p class="mt-1 text-xs text-muted-foreground">{{ operationLabel('results', item.stages.at(-1)?.result ?? '', t) }}</p></TableCell>
                <TableCell class="px-1"><Button variant="ghost" size="sm" class="h-auto w-full whitespace-normal px-1 py-2" :aria-label="`${t('operationAudit.openDetail')} #${item.id}`" @click="openDetail(item.id)">{{ t('operationAudit.openDetail') }}</Button></TableCell>
              </TableRow>
            </TableBody>
          </Table>
        </div>
        <Pagination :page="pageIndex + 1" :items-per-page="50" :total="Math.max(page.total, (pageIndex + 1) * 50 + (canNext ? 1 : 0))" @update:page="(next) => next > pageIndex + 1 ? state.nextPage() : state.previousPage()">
          <PaginationContent class="flex w-full flex-wrap items-center justify-between gap-2">
            <p class="text-sm text-muted-foreground" data-audit-count>{{ t('operationAudit.total', { count: page.total, page: pageIndex + 1 }) }}</p>
            <div class="flex gap-1"><PaginationPrevious :disabled="!canPrevious" data-audit-previous /><PaginationNext :disabled="!canNext" data-audit-next /></div>
          </PaginationContent>
        </Pagination>
      </template>
    </div>
    <template #loading><div class="flex flex-col gap-3 py-4" role="status"><p class="text-sm text-muted-foreground">{{ t('operationAudit.loading') }}</p><Skeleton v-for="index in 4" :key="index" class="h-14 w-full" /></div></template>
    <template #error><div class="flex flex-wrap items-center gap-3 py-6" role="alert" data-audit-error><p>{{ t('operationAudit.error') }}</p><Button variant="outline" @click="state.loadList">{{ t('operationAudit.retry') }}</Button></div></template>
    <template #modals>
      <Sheet :open="selectedId !== null" @update:open="(open) => { if (!open) closeDetail(); }">
        <SheetContent :side="desktop ? 'right' : 'bottom'" class="h-[90dvh] w-full gap-0 rounded-t-lg md:h-full md:rounded-none md:max-w-xl" data-audit-detail>
          <SheetHeader class="border-b pr-10"><SheetTitle>{{ t('operationAudit.detail') }}</SheetTitle><SheetDescription>{{ t('operationAudit.scope') }}</SheetDescription></SheetHeader>
          <div class="flex min-h-0 flex-1 flex-col gap-6 overflow-y-auto p-4 sm:p-6">
            <p v-if="detailLoading" role="status">{{ t('operationAudit.loading') }}</p>
            <div v-else-if="detailError" class="flex flex-col gap-3" role="alert"><p>{{ t('operationAudit.detailError') }}</p><Button variant="outline" @click="selectedId && state.openDetail(selectedId)">{{ t('operationAudit.retry') }}</Button></div>
            <template v-else-if="record">
              <div class="flex flex-col gap-2"><h2 class="text-lg font-semibold">{{ operationLabel('kinds', record.kind, t) }}</h2><p class="break-words text-sm">{{ targetLabel(record.target, t) }}</p><p class="break-all text-sm text-muted-foreground">{{ record.actor.identity.username }} · {{ operationLabel('roles', record.actor.role, t) }} · {{ formatTime(record.occurred_at) }}</p></div>
              <section class="flex flex-col gap-3"><h3 class="text-sm font-semibold">{{ t('operationAudit.summary') }}</h3><dl v-if="summaryFields.length" class="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)] gap-x-4 gap-y-2 text-sm"><template v-for="field in summaryFields" :key="field.label"><dt class="text-muted-foreground">{{ field.label }}</dt><dd class="break-words">{{ field.value }}</dd></template></dl><p v-else class="text-sm text-muted-foreground">{{ t('operationAudit.noSummary') }}</p></section>
              <section class="flex flex-col gap-3"><h3 class="text-sm font-semibold">{{ t('operationAudit.stages') }}</h3><ol class="flex flex-col gap-4"><li v-for="stage in record.stages" :key="stage.sequence" class="flex flex-col gap-2 border-l-2 pl-3" :data-audit-stage="stage.phase"><div class="flex flex-wrap items-center gap-2"><Badge variant="secondary">{{ operationLabel('phases', stage.phase, t) }}</Badge><span class="text-xs text-muted-foreground">{{ formatTime(stage.occurred_at) }}</span></div><p class="text-sm">{{ phaseMeaning(stage.phase, t) }}</p><p class="text-xs text-muted-foreground">{{ operationLabel('results', stage.result, t) }}</p></li></ol></section>
              <section v-if="record.links.parent_operation_id || detail?.children_count || requestId || targetLocation" class="flex flex-col items-start gap-2"><h3 class="text-sm font-semibold">{{ t('operationAudit.related') }}</h3>
                <Button v-if="record.links.parent_operation_id" variant="link" class="h-auto px-0" @click="openDetail(record.links.parent_operation_id)">{{ t('operationAudit.parent') }}</Button>
                <Button v-if="detail?.children_count" variant="link" class="h-auto px-0" @click="showChildren(record.id)">{{ t('operationAudit.children', { count: detail.children_count }) }}</Button>
                <Button v-if="requestId" variant="link" class="h-auto px-0" as-child><RouterLink :to="{ name: RouteName.Record, query: { request_id: requestId, record_tab: 'overview' } }">{{ t('operationAudit.request') }}</RouterLink></Button>
                <Button v-if="targetLocation" variant="link" class="h-auto px-0" as-child><RouterLink :to="targetLocation">{{ t('operationAudit.resource') }}</RouterLink></Button>
                <p class="text-xs text-muted-foreground">{{ t('operationAudit.historical') }}</p>
              </section>
            </template>
          </div>
        </SheetContent>
      </Sheet>
    </template>
  </CrudPageLayout>
</template>
