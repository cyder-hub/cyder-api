<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from "vue";
import { RouterLink, useRoute, useRouter } from "vue-router";
import { SlidersHorizontal } from "lucide-vue-next";
import { useMediaQuery } from "@vueuse/core";
import HelpHint from "@/components/HelpHint.vue";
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
import type { OperationAuditFilters, OperationTarget, OperationAssociation } from "@/services/types/operationAudit";
import OperationAuditFilter from "./OperationAuditFilter.vue";
import OperationChanges from "./OperationChanges.vue";
import { createOperationAuditState } from "./operationAuditState";
import { associationLabel, auditRouteQuery, auditTimeRange, batchCountLabel, formatAuditTime, knownChanges, localAuditTime, operationLabel, operationTargetLocation, parseAuditRoute, relatedAssociation, resultMeaning, targetFilterLabel, targetLabel } from "./operationAuditPresentation";
const { t, locale } = useAppI18n();
const route = useRoute(), router = useRouter();
const state = createOperationAuditState({ list: listOperationAudit, options: getOperationAuditOptions, detail: getOperationAudit });
const { filters, page, options, selectedId, loading, optionsLoading, detailLoading, error, optionsError, detailError, pageIndex, canNext, canPrevious } = state;
const intlLocale = computed(() => resolveIntlLocale(locale.value));
const formatTime = (value: number) => formatAuditTime(value, intlLocale.value);
const timezone = Intl.DateTimeFormat().resolvedOptions().timeZone;
const desktop = useMediaQuery("(min-width: 768px)");
const fromDraft = ref(""), toDraft = ref(""), timeError = ref(false);
const kindChoices = computed(() => options.value.kinds.map(value => ({ value, label: operationLabel("kinds", value, t) })));
const actorChoices = computed(() => options.value.actors.map(actor => ({ value: actor.user_id, label: `${actor.username ?? t('operationAudit.unavailable')} #${actor.user_id}` })));
const targetChoices = computed(() => options.value.targets.map(option => ({ value: option.value, label: associationLabel(option.association, t) })));
const resultChoices = computed(() => options.value.results.map(value => ({ value, label: operationLabel("results", value, t) })));
const record = computed(() => state.detail.value?.record);
const content = computed(() => record.value?.detail_json.content);
const associations = computed(() => state.detail.value?.associations ?? []);
const changes = computed(() => content.value ? knownChanges(content.value) : null);
const targetLocation = computed(() => record.value ? operationTargetLocation(record.value.target, currentAccountSubject()) : null);
const batchPage = ref(1);
const allBatchItems = computed(() => content.value?.kind === 'BATCH' ? content.value.items : []);
const batchItems = computed(() => allBatchItems.value.slice((batchPage.value - 1) * 10, batchPage.value * 10));
const itemAssociation = (target: OperationTarget) => relatedAssociation(target, associations.value);
const itemLabel = (target: OperationTarget) => { const value = itemAssociation(target); return value ? associationLabel(value, t) : `${targetLabel(target, t)} · ${t('operationAudit.unavailable')}`; };
const itemLocation = (target: OperationTarget) => { const value = itemAssociation(target); return value ? operationTargetLocation(value, currentAccountSubject()) : null; };
const related = computed(() => {
  const seen = new Set<string>();
  return associations.value.filter(value => { const key = `${value.target.kind}:${value.target.id}`; if (!['ROOT', 'RELATED'].includes(value.reference.kind) || seen.has(key) || value.target.kind === record.value?.target_kind && value.target.id === record.value?.target_id) return false; seen.add(key); return true; });
});
const location = (value: OperationAssociation) => operationTargetLocation(value, currentAccountSubject());
watch(() => record.value?.id, () => { batchPage.value = 1; });
let signature = "", rangeSignature = "";
watch(() => route.query, query => {
  const parsed = parseAuditRoute(query), nextSignature = JSON.stringify(parsed.filters);
  const canonical = auditRouteQuery(parsed.filters, parsed.selectedId);
  if (JSON.stringify(query) !== JSON.stringify(canonical)) { void router.replace({ query: canonical }); return; }
  if (signature !== nextSignature) {
    signature = nextSignature;
    const nextRange = JSON.stringify([parsed.filters.from_ms, parsed.filters.to_ms]);
    if (nextRange !== rangeSignature) { rangeSignature = nextRange; fromDraft.value = localAuditTime(parsed.filters.from_ms); toDraft.value = localAuditTime(parsed.filters.to_ms); timeError.value = false; }
    void state.applyFilters(parsed.filters);
  }
  if (parsed.selectedId !== undefined && parsed.selectedId !== selectedId.value) void state.openDetail(parsed.selectedId);
  else if (parsed.selectedId === undefined) state.closeDetail();
}, { immediate: true });
function setFilters(next: OperationAuditFilters) { void router.replace({ query: auditRouteQuery(next) }); }
function selectFilter(key: "kind" | "actor_user_id" | "target" | "result", value: string) { const next = { ...filters.value }; delete next[key]; if (value) Object.assign(next, { [key]: value }); setFilters(next); }
function applyTime() { const range = auditTimeRange(fromDraft.value, toDraft.value); timeError.value = range === null; if (range) setFilters({ ...filters.value, ...range }); }
function resetFilters() { fromDraft.value = toDraft.value = ""; timeError.value = false; if (signature === JSON.stringify({})) void state.applyFilters({}); setFilters({}); }
function openDetail(id: string) { void router.replace({ query: auditRouteQuery(filters.value, id) }); }
function closeDetail() { state.closeDetail(); void router.replace({ query: auditRouteQuery(filters.value) }); }
const stopScope = onAccountScopeChange(() => { fromDraft.value = toDraft.value = ""; timeError.value = false; if (route.name === RouteName.OperationAudit) void router.replace({ query: {} }); });
onUnmounted(() => { stopScope(); state.dispose(); });
</script>

<template>
  <CrudPageLayout :title="t('operationAudit.title')" :help="t('operationAudit.help')" :loading="loading" :error="error ? t('operationAudit.error') : null" state-mode="inline">
    <div class="flex min-w-0 flex-col gap-4" data-operation-audit>
      <div class="grid min-w-0 grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-4">
        <OperationAuditFilter id="audit-kind" :label="t('operationAudit.kind')" :all-label="t('operationAudit.all')" :value="filters.kind ?? ''" :selected-label="filters.kind ? operationLabel('kinds', filters.kind, t) : undefined" :options="kindChoices" :disabled="optionsLoading" @change="selectFilter('kind', $event)" />
        <OperationAuditFilter id="audit-actor" :label="t('operationAudit.actor')" :all-label="t('operationAudit.all')" :value="filters.actor_user_id ?? ''" :selected-label="actorChoices.find(value => value.value === filters.actor_user_id)?.label ?? `${t('operationAudit.actor')} #${filters.actor_user_id}`" :options="actorChoices" :disabled="optionsLoading" @change="selectFilter('actor_user_id', $event)" />
        <OperationAuditFilter id="audit-target" :label="t('operationAudit.target')" :all-label="t('operationAudit.all')" :value="filters.target ?? ''" :selected-label="filters.target ? targetFilterLabel(filters.target, options.targets, t) : undefined" :options="targetChoices" :disabled="optionsLoading" @change="selectFilter('target', $event)" />
        <OperationAuditFilter id="audit-result" :label="t('operationAudit.result')" :all-label="t('operationAudit.all')" :value="filters.result ?? ''" :selected-label="filters.result ? operationLabel('results', filters.result, t) : undefined" :options="resultChoices" :disabled="optionsLoading" @change="selectFilter('result', $event)" />
      </div>
      <div class="flex flex-wrap items-center gap-2">
        <Popover><PopoverTrigger as-child><Button variant="outline" id="audit-more"><SlidersHorizontal data-icon="inline-start" />{{ t('operationAudit.more') }}</Button></PopoverTrigger>
          <PopoverContent align="start" class="flex w-[min(24rem,calc(100vw-2rem))] flex-col gap-4">
            <div class="flex flex-col gap-2"><Label for="audit-from">{{ t('operationAudit.from') }}</Label><Input id="audit-from" v-model="fromDraft" type="datetime-local" step="1" class="min-w-0" /></div>
            <div class="flex flex-col gap-2"><Label for="audit-to">{{ t('operationAudit.to') }}</Label><Input id="audit-to" v-model="toDraft" type="datetime-local" step="1" class="min-w-0" /></div>
            <p class="text-xs text-muted-foreground">{{ t('operationAudit.timezone', { zone: timezone }) }}</p>
            <p v-if="timeError" class="text-sm text-destructive" role="alert">{{ t('operationAudit.invalidTime') }}</p>
            <Button id="audit-apply-time" @click="applyTime">{{ t('operationAudit.apply') }}</Button>
          </PopoverContent>
        </Popover>
        <Button variant="ghost" data-audit-clear @click="resetFilters">{{ t('operationAudit.reset') }}</Button>
      </div>
      <div v-if="filters.from_ms !== undefined || filters.to_ms !== undefined" class="flex flex-wrap gap-3 text-sm text-muted-foreground"><span v-if="filters.from_ms !== undefined">{{ t('operationAudit.from') }} {{ formatTime(filters.from_ms) }}</span><span v-if="filters.to_ms !== undefined">{{ t('operationAudit.to') }} {{ formatTime(filters.to_ms) }}</span></div>
      <div v-if="optionsError" class="flex flex-wrap items-center gap-2 text-sm" role="alert"><p>{{ t('operationAudit.optionsError') }}</p><Button variant="outline" size="sm" @click="state.loadOptions">{{ t('operationAudit.retryOptions') }}</Button></div>
      <HelpHint v-if="options.actors_truncated || options.targets_truncated" :label="t('operationAudit.more')" :content="t('operationAudit.truncated')" />
      <template v-if="!loading && !error">
        <div class="min-w-0 overflow-hidden border">
          <Table class="w-full table-fixed"><TableHeader><TableRow><TableHead class="hidden w-40 md:table-cell">{{ t('operationAudit.time') }}</TableHead><TableHead>{{ t('operationAudit.kind') }}</TableHead><TableHead class="hidden w-40 lg:table-cell">{{ t('operationAudit.actor') }}</TableHead><TableHead class="w-28 sm:w-44">{{ t('operationAudit.result') }}</TableHead><TableHead class="w-16"><span class="sr-only">{{ t('operationAudit.detail') }}</span></TableHead></TableRow></TableHeader>
            <TableBody><TableEmpty v-if="page.items.length === 0" :colspan="5" class="whitespace-normal"><p data-audit-empty>{{ t('operationAudit.empty') }}</p></TableEmpty>
              <TableRow v-for="item in page.items" :key="item.id" :data-audit-id="item.id">
                <TableCell class="hidden whitespace-normal text-muted-foreground md:table-cell">{{ formatTime(item.occurred_at) }}</TableCell>
                <TableCell class="whitespace-normal"><div class="flex min-w-0 flex-col gap-1"><p class="break-words font-medium">{{ operationLabel('kinds', item.operation_kind, t) }}</p><p class="break-words text-xs text-muted-foreground">{{ item.target.available && item.target.name ? item.target.name : associationLabel(item.target, t) }}</p><p class="break-all text-xs text-muted-foreground lg:hidden">{{ item.actor_username ?? `#${item.actor_user_id}` }}</p><p class="text-xs text-muted-foreground md:hidden">{{ formatTime(item.occurred_at) }}</p></div></TableCell>
                <TableCell class="hidden whitespace-normal lg:table-cell"><p class="break-all">{{ item.actor_username ?? `#${item.actor_user_id}` }}</p></TableCell>
                <TableCell class="whitespace-normal"><Badge variant="secondary" class="whitespace-normal">{{ operationLabel('results', item.result, t) }}</Badge><p v-if="item.batch_counts" class="mt-1 break-words text-xs text-muted-foreground">{{ batchCountLabel(item.batch_counts, t) }}</p><p v-if="item.post_commit_failure_count" class="mt-1 text-xs" data-audit-post-commit>{{ t('operationAudit.postCommitSummary', { count: item.post_commit_failure_count }) }}</p></TableCell>
                <TableCell class="px-1"><Button variant="ghost" size="sm" class="h-auto w-full whitespace-normal px-1 py-2" :aria-label="`${t('operationAudit.openDetail')} #${item.id}`" @click="openDetail(item.id)">{{ t('operationAudit.openDetail') }}</Button></TableCell>
              </TableRow>
            </TableBody>
          </Table>
        </div>
        <Pagination :page="pageIndex + 1" :items-per-page="50" :total="Math.max(page.total, (pageIndex + 1) * 50 + (canNext ? 1 : 0))" @update:page="next => next > pageIndex + 1 ? state.nextPage() : state.previousPage()"><PaginationContent class="flex w-full flex-wrap items-center justify-between gap-2"><p class="text-sm text-muted-foreground" data-audit-count>{{ t('operationAudit.total', { count: page.total, page: pageIndex + 1 }) }}</p><div class="flex gap-1"><PaginationPrevious :disabled="!canPrevious" data-audit-previous /><PaginationNext :disabled="!canNext" data-audit-next /></div></PaginationContent></Pagination>
      </template>
    </div>
    <template #loading><div class="flex flex-col gap-3 py-4" role="status"><p class="text-sm text-muted-foreground">{{ t('operationAudit.loading') }}</p><Skeleton v-for="index in 4" :key="index" class="h-14 w-full" /></div></template>
    <template #error><div class="flex flex-wrap items-center gap-3 py-6" role="alert" data-audit-error><p>{{ t('operationAudit.error') }}</p><Button variant="outline" @click="state.loadList">{{ t('operationAudit.retry') }}</Button></div></template>
    <template #modals><Sheet :open="selectedId !== null" @update:open="open => { if (!open) closeDetail(); }"><SheetContent :side="desktop ? 'right' : 'bottom'" class="h-[90dvh] w-full gap-0 rounded-t-lg md:h-full md:rounded-none md:max-w-2xl" data-audit-detail>
      <SheetHeader class="border-b pr-10"><SheetTitle>{{ t('operationAudit.detail') }}</SheetTitle><SheetDescription>{{ t('operationAudit.scope') }}</SheetDescription></SheetHeader>
      <div class="flex min-h-0 flex-1 flex-col gap-6 overflow-y-auto p-4 sm:p-6">
        <p v-if="detailLoading" role="status">{{ t('operationAudit.loading') }}</p>
        <div v-else-if="detailError" class="flex flex-col gap-3" role="alert"><p>{{ t('operationAudit.detailError') }}</p><Button variant="outline" @click="selectedId && state.openDetail(selectedId)">{{ t('operationAudit.retry') }}</Button></div>
        <template v-else-if="record && content">
          <header class="flex min-w-0 flex-col gap-2"><h2 class="text-lg font-semibold">{{ operationLabel('kinds', record.operation_kind, t) }}</h2><p class="break-words text-sm">{{ targetLabel(record.target.target, t) }}</p><p v-if="record.target.available && record.target.name" class="break-words text-xs text-muted-foreground">{{ t('operationAudit.currentName') }} · {{ record.target.name }}</p><p v-if="!record.target.available" class="text-xs text-muted-foreground">{{ t('operationAudit.unavailable') }}</p><p class="break-words text-sm text-muted-foreground">{{ t('operationAudit.actor') }} #{{ record.actor_user_id }}<template v-if="record.actor_username"> · {{ t('operationAudit.currentName') }}: {{ record.actor_username }}</template></p><p class="text-xs text-muted-foreground">{{ formatTime(record.occurred_at) }}</p><RouterLink v-if="targetLocation" :to="targetLocation" class="text-sm underline underline-offset-4">{{ t('operationAudit.resource') }}</RouterLink></header>
          <section class="flex flex-col gap-2" :data-audit-result="record.result"><Badge variant="secondary" class="self-start">{{ operationLabel('results', record.result, t) }}</Badge><p class="text-sm text-muted-foreground">{{ resultMeaning(record.result, t) }}</p><p v-if="record.batch_counts" class="text-sm">{{ batchCountLabel(record.batch_counts, t) }}</p><p v-if="content.kind === 'APPLIED' && content.post_commit_failure" class="text-sm" data-audit-post-commit>{{ operationLabel('postCommit', content.post_commit_failure, t) }}</p><p v-if="content.kind === 'FAILED'" class="text-sm">{{ operationLabel('failures', content.reason, t) }}</p><p v-if="content.kind === 'UNKNOWN'" class="text-sm">{{ operationLabel('unknown', content.reason, t) }}</p><p v-if="content.kind === 'SECRET_RELEASED'" class="text-sm">{{ t('operationAudit.secretReleased') }}</p></section>
          <section v-if="changes" class="flex min-w-0 flex-col gap-3"><h3 class="text-sm font-semibold">{{ t(content.kind === 'UNKNOWN' ? 'operationAudit.knownChanges' : 'operationAudit.changesTitle') }}</h3><OperationChanges :changes="changes" :target="record.target.target" :associations="associations" /></section>
          <section v-if="content.kind === 'BATCH'" class="flex min-w-0 flex-col gap-4" data-audit-batch>
            <h3 class="text-sm font-semibold">{{ t('operationAudit.batchItems', { count: content.items.length }) }}</h3>
            <article v-for="(item, index) in batchItems" :key="(batchPage - 1) * 10 + index" class="flex min-w-0 flex-col gap-3 border-b pb-5 last:border-0" :data-audit-outcome="item.outcome.outcome">
              <div class="flex flex-wrap items-start justify-between gap-2"><RouterLink v-if="itemLocation(item.target)" :to="itemLocation(item.target)!" class="min-w-0 break-words text-sm underline underline-offset-4">{{ itemLabel(item.target) }}</RouterLink><p v-else class="min-w-0 break-words text-sm">{{ itemLabel(item.target) }}</p><Badge variant="outline">{{ operationLabel('outcomes', item.outcome.outcome, t) }}</Badge></div>
              <p v-if="item.unresolved_public_name" class="break-words text-sm">{{ t('operationAudit.intendedName') }} · {{ item.unresolved_public_name }}</p>
              <p v-if="item.outcome.outcome === 'APPLIED' && item.outcome.post_commit_failure" class="text-sm" data-audit-post-commit>{{ operationLabel('postCommit', item.outcome.post_commit_failure, t) }}</p>
              <p v-if="item.outcome.outcome === 'FAILED'" class="text-sm text-muted-foreground">{{ operationLabel('failures', item.outcome.reason, t) }}</p>
              <p v-if="item.outcome.outcome === 'UNKNOWN'" class="text-sm text-muted-foreground">{{ operationLabel('unknown', item.outcome.reason, t) }}</p>
              <OperationChanges v-if="knownChanges(item.outcome)" :changes="knownChanges(item.outcome)!" :target="item.target" :associations="associations" />
            </article>
            <Pagination v-if="content.items.length > 10" v-model:page="batchPage" :items-per-page="10" :total="content.items.length"><PaginationContent class="flex items-center justify-between"><p class="text-xs text-muted-foreground">{{ t('operationAudit.batchPage', { page: batchPage }) }}</p><div class="flex gap-1"><PaginationPrevious :disabled="batchPage === 1" data-audit-batch-previous /><PaginationNext :disabled="batchPage * 10 >= content.items.length" data-audit-batch-next /></div></PaginationContent></Pagination>
          </section>
          <section v-if="related.length && content.kind !== 'BATCH'" class="flex min-w-0 flex-col gap-2"><h3 class="text-sm font-semibold">{{ t('operationAudit.related') }}</h3><template v-for="(value, index) in related" :key="index"><RouterLink v-if="location(value)" :to="location(value)!" class="break-words text-sm underline underline-offset-4">{{ associationLabel(value, t) }}</RouterLink><p v-else class="break-words text-sm text-muted-foreground">{{ associationLabel(value, t) }}</p></template></section>
        </template>
      </div>
    </SheetContent></Sheet></template>
  </CrudPageLayout>
</template>
