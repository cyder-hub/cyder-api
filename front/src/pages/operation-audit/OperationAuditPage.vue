<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from "vue";
import { RouterLink, useRoute, useRouter } from "vue-router";
import { RotateCcw, SlidersHorizontal } from "lucide-vue-next";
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
import { associationLabel, auditRouteQuery, auditTimeRange, batchCountLabel, formatAuditTime, appliedChanges, localAuditTime, operationLabel, operationTargetLocation, parseAuditRoute, relatedAssociation, resultMeaning, targetFilterLabel, targetLabel } from "./operationAuditPresentation";

const { t, locale } = useAppI18n();
const route = useRoute(), router = useRouter();
const state = createOperationAuditState({ list: listOperationAudit, options: getOperationAuditOptions, detail: getOperationAudit });
const { filters, page, options, selectedId, loading, optionsLoading, detailLoading, error, optionsError, detailError, pageIndex, canNext, canPrevious } = state;
const intlLocale = computed(() => resolveIntlLocale(locale.value));
const formatTime = (value: number) => formatAuditTime(value, intlLocale.value);
const timezone = Intl.DateTimeFormat().resolvedOptions().timeZone;
const desktop = useMediaQuery("(min-width: 768px)");
const fromDraft = ref(""), toDraft = ref(""), timeError = ref(false);
const hasLoaded = ref(false);
watch([loading, error], ([isLoading, hasError]) => {
  if (!isLoading && !hasError) hasLoaded.value = true;
});
const isInitialLoading = computed(() => loading.value && !hasLoaded.value);

const kindChoices = computed(() => options.value.kinds.map(value => ({ value, label: operationLabel("kinds", value, t) })));
const actorChoices = computed(() => options.value.actors.map(actor => ({ value: actor.user_id, label: `${actor.username ?? t("operationAudit.unavailable")} #${actor.user_id}` })));
const targetChoices = computed(() => options.value.targets.map(option => ({ value: option.value, label: associationLabel(option.association, t) })));
const resultChoices = computed(() => options.value.results.map(value => ({ value, label: operationLabel("results", value, t) })));
const record = computed(() => state.detail.value?.record);
const content = computed(() => record.value?.detail_json.content);
const associations = computed(() => state.detail.value?.associations ?? []);
const changes = computed(() => content.value ? appliedChanges(content.value) : null);
const targetLocation = computed(() => record.value ? operationTargetLocation(record.value.target, currentAccountSubject()) : null);
const batchPage = ref(1);
const allBatchItems = computed(() => content.value?.kind === "BATCH" ? content.value.items : []);
const batchItems = computed(() => allBatchItems.value.slice((batchPage.value - 1) * 10, batchPage.value * 10));
const itemAssociation = (target: OperationTarget) => relatedAssociation(target, associations.value);
const itemLabel = (target: OperationTarget) => { const value = itemAssociation(target); return value ? associationLabel(value, t) : `${targetLabel(target, t)} · ${t("operationAudit.unavailable")}`; };
const itemLocation = (target: OperationTarget) => { const value = itemAssociation(target); return value ? operationTargetLocation(value, currentAccountSubject()) : null; };
const related = computed(() => {
  const seen = new Set<string>();
  return associations.value.filter(value => { const key = `${value.target.kind}:${value.target.id}`; if (!["ROOT", "RELATED"].includes(value.reference.kind) || seen.has(key) || value.target.kind === record.value?.target_kind && value.target.id === record.value?.target_id) return false; seen.add(key); return true; });
});
const location = (value: OperationAssociation) => operationTargetLocation(value, currentAccountSubject());

function resultBadgeClass(result: string): string {
  if (result === "SUCCESS") return "border-emerald-200 bg-emerald-50 text-emerald-700";
  if (result === "PARTIAL") return "border-amber-200 bg-amber-50 text-amber-800";
  if (result === "FAILED") return "border-red-200 bg-red-50 text-red-700";
  return "border-gray-200 bg-gray-100 text-gray-600";
}
function resultDotClass(result: string): string {
  if (result === "SUCCESS") return "bg-emerald-500";
  if (result === "PARTIAL") return "bg-amber-500";
  if (result === "FAILED") return "bg-red-500";
  return "bg-gray-400";
}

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
const stopScope = onAccountScopeChange(() => { hasLoaded.value = false; fromDraft.value = toDraft.value = ""; timeError.value = false; if (route.name === RouteName.OperationAudit) void router.replace({ query: {} }); });
onUnmounted(() => { stopScope(); state.dispose(); });
</script>

<template>
  <CrudPageLayout
    :title="t('operationAudit.title')"
    :loading="isInitialLoading"
    :error="error ? t('operationAudit.error') : null"
    state-mode="inline"
  >
    <div class="flex min-w-0 flex-col gap-4" data-operation-audit>
      <section class="flex flex-col gap-3 rounded-xl border border-gray-200/80 bg-white p-3.5">
        <div class="grid min-w-0 grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-4">
          <OperationAuditFilter id="audit-kind" :label="t('operationAudit.kind')" :all-label="t('operationAudit.all')" :value="filters.kind ?? ''" :selected-label="filters.kind ? operationLabel('kinds', filters.kind, t) : undefined" :options="kindChoices" :disabled="optionsLoading" @change="selectFilter('kind', $event)" />
          <OperationAuditFilter id="audit-actor" :label="t('operationAudit.actor')" :all-label="t('operationAudit.all')" :value="filters.actor_user_id ?? ''" :selected-label="actorChoices.find(value => value.value === filters.actor_user_id)?.label ?? `${t('operationAudit.actor')} #${filters.actor_user_id}`" :options="actorChoices" :disabled="optionsLoading" @change="selectFilter('actor_user_id', $event)" />
          <OperationAuditFilter id="audit-target" :label="t('operationAudit.target')" :all-label="t('operationAudit.all')" :value="filters.target ?? ''" :selected-label="filters.target ? targetFilterLabel(filters.target, options.targets, t) : undefined" :options="targetChoices" :disabled="optionsLoading" @change="selectFilter('target', $event)" />
          <OperationAuditFilter id="audit-result" :label="t('operationAudit.result')" :all-label="t('operationAudit.all')" :value="filters.result ?? ''" :selected-label="filters.result ? operationLabel('results', filters.result, t) : undefined" :options="resultChoices" :disabled="optionsLoading" @change="selectFilter('result', $event)" />
        </div>
        <div class="flex flex-wrap items-center gap-2 border-t border-gray-100 pt-2.5">
          <Popover>
            <PopoverTrigger as-child>
              <Button variant="outline" size="sm" id="audit-more" class="h-8 text-xs">
                <SlidersHorizontal class="h-3.5 w-3.5" data-icon="inline-start" />{{ t("operationAudit.more") }}
              </Button>
            </PopoverTrigger>
            <PopoverContent align="start" class="flex w-[min(24rem,calc(100vw-2rem))] flex-col gap-4">
              <div class="flex flex-col gap-1.5">
                <Label for="audit-from" class="text-xs text-gray-600">{{ t("operationAudit.from") }}</Label>
                <Input id="audit-from" v-model="fromDraft" type="datetime-local" step="1" class="min-w-0 font-mono text-xs" />
              </div>
              <div class="flex flex-col gap-1.5">
                <Label for="audit-to" class="text-xs text-gray-600">{{ t("operationAudit.to") }}</Label>
                <Input id="audit-to" v-model="toDraft" type="datetime-local" step="1" class="min-w-0 font-mono text-xs" />
              </div>
              <p class="text-xs text-gray-500">{{ t("operationAudit.timezone", { zone: timezone }) }}</p>
              <p v-if="timeError" class="text-xs text-red-600" role="alert">{{ t("operationAudit.invalidTime") }}</p>
              <Button id="audit-apply-time" size="sm" @click="applyTime">{{ t("operationAudit.apply") }}</Button>
            </PopoverContent>
          </Popover>
          <Button variant="ghost" size="sm" class="h-8 gap-1.5 text-xs text-gray-600 hover:text-gray-900" data-audit-clear @click="resetFilters">
            <RotateCcw class="h-3.5 w-3.5" />{{ t("operationAudit.reset") }}
          </Button>
          <div v-if="filters.from_ms !== undefined || filters.to_ms !== undefined" class="flex flex-wrap items-center gap-1.5 text-xs text-gray-600">
            <Badge v-if="filters.from_ms !== undefined" variant="outline" class="border-gray-200/80 bg-gray-50 font-mono text-[11px]">
              {{ t("operationAudit.from") }} {{ formatTime(filters.from_ms) }}
            </Badge>
            <Badge v-if="filters.to_ms !== undefined" variant="outline" class="border-gray-200/80 bg-gray-50 font-mono text-[11px]">
              {{ t("operationAudit.to") }} {{ formatTime(filters.to_ms) }}
            </Badge>
          </div>
          <HelpHint v-if="options.actors_truncated || options.targets_truncated" :label="t('operationAudit.more')" :content="t('operationAudit.truncated')" />
          <HelpHint class="ml-auto" :label="t('operationAudit.title')" :content="t('operationAudit.help')" />
        </div>
        <div v-if="optionsError" class="flex flex-wrap items-center gap-2 rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-xs text-red-700" role="alert">
          <p>{{ t("operationAudit.optionsError") }}</p>
          <Button variant="outline" size="sm" @click="state.loadOptions">{{ t("operationAudit.retryOptions") }}</Button>
        </div>
      </section>

      <template v-if="!isInitialLoading && !error">
        <div
          class="min-w-0 overflow-hidden rounded-xl border border-gray-200/80 bg-white"
          :class="{ 'opacity-60 transition-opacity': loading }"
        >
          <Table class="w-full table-fixed">
            <TableHeader>
              <TableRow class="border-b border-gray-200/80 bg-gray-50/80 hover:bg-gray-50/80">
                <TableHead class="hidden w-44 text-xs font-medium text-gray-500 md:table-cell">{{ t("operationAudit.time") }}</TableHead>
                <TableHead class="text-xs font-medium text-gray-500">{{ t("operationAudit.kind") }}</TableHead>
                <TableHead class="hidden w-40 text-xs font-medium text-gray-500 lg:table-cell">{{ t("operationAudit.actor") }}</TableHead>
                <TableHead class="w-28 text-xs font-medium text-gray-500 sm:w-44">{{ t("operationAudit.result") }}</TableHead>
                <TableHead class="w-20 text-right text-xs font-medium text-gray-500"><span class="sr-only">{{ t("operationAudit.detail") }}</span></TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              <TableEmpty v-if="page.items.length === 0" :colspan="5" class="whitespace-normal py-12 text-gray-500">
                <p data-audit-empty>{{ t("operationAudit.empty") }}</p>
              </TableEmpty>
              <TableRow
                v-for="item in page.items"
                :key="item.id"
                :data-audit-id="item.id"
                class="border-b border-gray-100 transition-colors hover:bg-gray-50/70"
              >
                <TableCell class="hidden whitespace-normal font-mono text-xs text-gray-500 md:table-cell">
                  {{ formatTime(item.occurred_at) }}
                </TableCell>
                <TableCell class="whitespace-normal">
                  <div class="flex min-w-0 flex-col gap-0.5">
                    <p class="break-words text-sm font-medium text-gray-900">{{ operationLabel("kinds", item.operation_kind, t) }}</p>
                    <p class="break-words text-xs text-gray-500">{{ item.target.available && item.target.name ? item.target.name : associationLabel(item.target, t) }}</p>
                    <p class="break-all font-mono text-[11px] text-gray-500 lg:hidden">{{ item.actor_username ?? `#${item.actor_user_id}` }}</p>
                    <p class="font-mono text-[11px] text-gray-400 md:hidden">{{ formatTime(item.occurred_at) }}</p>
                  </div>
                </TableCell>
                <TableCell class="hidden whitespace-normal lg:table-cell">
                  <p class="break-all font-mono text-xs text-gray-700">{{ item.actor_username ?? `#${item.actor_user_id}` }}</p>
                </TableCell>
                <TableCell class="whitespace-normal">
                  <Badge variant="outline" :class="['gap-1.5 whitespace-normal font-medium', resultBadgeClass(item.result)]">
                    <span class="h-1.5 w-1.5 shrink-0 rounded-full" :class="resultDotClass(item.result)" />
                    {{ operationLabel("results", item.result, t) }}
                  </Badge>
                  <p v-if="item.batch_counts" class="mt-1 break-words text-[11px] text-gray-500">{{ batchCountLabel(item.batch_counts, t) }}</p>
                  <p v-if="item.post_commit_failure_count" class="mt-1 text-[11px] text-amber-700" data-audit-post-commit>{{ t("operationAudit.postCommitSummary", { count: item.post_commit_failure_count }) }}</p>
                </TableCell>
                <TableCell class="px-2 text-right">
                  <Button
                    variant="ghost"
                    size="sm"
                    class="h-8 whitespace-normal px-2.5 text-xs text-gray-700 hover:text-gray-950"
                    :aria-label="`${t('operationAudit.openDetail')} #${item.id}`"
                    @click="openDetail(item.id)"
                  >
                    {{ t("operationAudit.openDetail") }}
                  </Button>
                </TableCell>
              </TableRow>
            </TableBody>
          </Table>
        </div>

        <Pagination
          :page="pageIndex + 1"
          :items-per-page="50"
          :total="Math.max(page.total, (pageIndex + 1) * 50 + (canNext ? 1 : 0))"
          @update:page="next => next > pageIndex + 1 ? state.nextPage() : state.previousPage()"
        >
          <PaginationContent class="flex w-full flex-wrap items-center justify-between gap-2">
            <p class="text-xs tabular-nums text-gray-500" data-audit-count>{{ t("operationAudit.total", { count: page.total, page: pageIndex + 1 }) }}</p>
            <div class="flex gap-1">
              <PaginationPrevious :disabled="!canPrevious" data-audit-previous />
              <PaginationNext :disabled="!canNext" data-audit-next />
            </div>
          </PaginationContent>
        </Pagination>
      </template>
    </div>

    <template #loading>
      <div class="overflow-hidden rounded-xl border border-gray-200/80 bg-white" role="status">
        <span class="sr-only">{{ t("operationAudit.loading") }}</span>
        <div class="grid grid-cols-4 gap-4 border-b border-gray-200/80 bg-gray-50/80 px-4 py-3">
          <Skeleton v-for="i in 4" :key="i" class="h-3.5 w-20" />
        </div>
        <div class="divide-y divide-gray-100">
          <div v-for="index in 6" :key="index" class="grid grid-cols-4 items-center gap-4 px-4 py-3.5">
            <Skeleton class="h-3.5 w-28" />
            <div class="space-y-1.5">
              <Skeleton class="h-4 w-36" />
              <Skeleton class="h-3 w-24" />
            </div>
            <Skeleton class="h-5 w-20 rounded-full" />
            <Skeleton class="ml-auto h-7 w-16" />
          </div>
        </div>
      </div>
    </template>

    <template #error>
      <div class="flex flex-wrap items-center gap-3 rounded-xl border border-red-200 bg-red-50 px-4 py-4 text-sm text-red-700" role="alert" data-audit-error>
        <p>{{ t("operationAudit.error") }}</p>
        <Button variant="outline" size="sm" @click="state.loadList">{{ t("operationAudit.retry") }}</Button>
      </div>
    </template>

    <template #modals>
      <Sheet :open="selectedId !== null" @update:open="open => { if (!open) closeDetail(); }">
        <SheetContent :side="desktop ? 'right' : 'bottom'" class="h-[90dvh] w-full gap-0 rounded-t-xl bg-gray-50 md:h-full md:rounded-none md:max-w-2xl" data-audit-detail>
          <SheetHeader class="border-b border-gray-200/80 bg-white pr-10">
            <SheetTitle>{{ t("operationAudit.detail") }}</SheetTitle>
            <SheetDescription>{{ t("operationAudit.scope") }}</SheetDescription>
          </SheetHeader>
          <div class="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto p-4 sm:p-5">
            <div v-if="detailLoading" class="space-y-3" role="status">
              <span class="sr-only">{{ t("operationAudit.loading") }}</span>
              <Skeleton class="h-28 w-full rounded-xl" />
              <Skeleton class="h-24 w-full rounded-xl" />
            </div>
            <div v-else-if="detailError" class="flex flex-col gap-3 rounded-xl border border-red-200 bg-red-50 p-4 text-sm text-red-700" role="alert">
              <p>{{ t("operationAudit.detailError") }}</p>
              <Button variant="outline" size="sm" class="self-start" @click="selectedId && state.openDetail(selectedId)">{{ t("operationAudit.retry") }}</Button>
            </div>
            <template v-else-if="record && content">
              <header class="flex min-w-0 flex-col gap-1.5 rounded-xl border border-gray-200/80 bg-white p-4">
                <h2 class="text-base font-semibold text-gray-900">{{ operationLabel("kinds", record.operation_kind, t) }}</h2>
                <p class="break-words text-sm text-gray-800">{{ targetLabel(record.target.target, t) }}</p>
                <p v-if="record.target.available && record.target.name" class="break-words text-xs text-gray-500">
                  {{ t("operationAudit.currentName") }} · {{ record.target.name }}
                </p>
                <p v-if="!record.target.available" class="text-xs text-gray-500">{{ t("operationAudit.unavailable") }}</p>
                <div class="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 border-t border-gray-100 pt-2.5 text-xs text-gray-500">
                  <span class="break-words">
                    {{ t("operationAudit.actor") }} <span class="font-mono text-gray-700">#{{ record.actor_user_id }}</span><template v-if="record.actor_username"> · {{ t("operationAudit.currentName") }}: <span class="font-mono text-gray-700">{{ record.actor_username }}</span></template>
                  </span>
                  <span class="font-mono text-gray-500">{{ formatTime(record.occurred_at) }}</span>
                </div>
                <RouterLink v-if="targetLocation" :to="targetLocation" class="mt-1 self-start text-xs font-medium text-gray-900 underline underline-offset-4">
                  {{ t("operationAudit.resource") }}
                </RouterLink>
              </header>

              <section class="flex flex-col gap-2 rounded-xl border border-gray-200/80 bg-white p-4" :data-audit-result="record.result">
                <Badge variant="outline" :class="['self-start gap-1.5 font-medium', resultBadgeClass(record.result)]">
                  <span class="h-1.5 w-1.5 shrink-0 rounded-full" :class="resultDotClass(record.result)" />
                  {{ operationLabel("results", record.result, t) }}
                </Badge>
                <p class="text-xs leading-5 text-gray-600">{{ resultMeaning(record.result, t) }}</p>
                <p v-if="record.batch_counts" class="text-xs font-medium text-gray-800">{{ batchCountLabel(record.batch_counts, t) }}</p>
                <p v-if="content.kind === 'APPLIED' && content.post_commit_failure" class="rounded-lg border border-amber-200 bg-amber-50 px-3 py-2 text-xs text-amber-900" data-audit-post-commit>{{ operationLabel("postCommit", content.post_commit_failure, t) }}</p>
                <p v-if="content.kind === 'FAILED'" class="text-xs text-red-700">{{ operationLabel("failures", content.reason, t) }}</p>
                <p v-if="content.kind === 'UNKNOWN'" class="text-xs text-gray-700">{{ operationLabel("unknown", content.reason, t) }}</p>
                <p v-if="content.kind === 'SECRET_RELEASED'" class="text-xs text-gray-700">{{ t("operationAudit.secretReleased") }}</p>
              </section>

              <section v-if="changes" class="flex min-w-0 flex-col gap-2.5">
                <h3 class="text-xs font-semibold uppercase tracking-wider text-gray-500">{{ t("operationAudit.changesTitle") }}</h3>
                <OperationChanges :changes="changes" :target="record.target.target" :associations="associations" />
              </section>

              <section v-if="content.kind === 'BATCH'" class="flex min-w-0 flex-col gap-3" data-audit-batch>
                <h3 class="text-xs font-semibold uppercase tracking-wider text-gray-500">{{ t("operationAudit.batchItems", { count: content.items.length }) }}</h3>
                <article
                  v-for="(item, index) in batchItems"
                  :key="(batchPage - 1) * 10 + index"
                  class="flex min-w-0 flex-col gap-2.5 rounded-xl border border-gray-200/80 bg-white p-3.5"
                  :data-audit-outcome="item.outcome.kind"
                >
                  <div class="flex flex-wrap items-start justify-between gap-2">
                    <RouterLink v-if="itemLocation(item.target)" :to="itemLocation(item.target)!" class="min-w-0 break-words text-sm font-medium text-gray-900 underline underline-offset-4">
                      {{ itemLabel(item.target) }}
                    </RouterLink>
                    <p v-else class="min-w-0 break-words text-sm font-medium text-gray-900">{{ itemLabel(item.target) }}</p>
                    <Badge variant="outline" class="shrink-0 font-medium">{{ operationLabel("outcomes", item.outcome.kind, t) }}</Badge>
                  </div>
                  <p v-if="item.unresolved_public_name" class="break-words text-xs text-gray-700">{{ t("operationAudit.intendedName") }} · {{ item.unresolved_public_name }}</p>
                  <p v-if="item.outcome.kind === 'APPLIED' && item.outcome.post_commit_failure" class="rounded-lg border border-amber-200 bg-amber-50 px-2.5 py-1.5 text-xs text-amber-900" data-audit-post-commit>{{ operationLabel("postCommit", item.outcome.post_commit_failure, t) }}</p>
                  <p v-if="item.outcome.kind === 'FAILED'" class="text-xs text-red-700">{{ operationLabel("failures", item.outcome.reason, t) }}</p>
                  <p v-if="item.outcome.kind === 'UNKNOWN'" class="text-xs text-gray-600">{{ operationLabel("unknown", item.outcome.reason, t) }}</p>
                  <OperationChanges v-if="appliedChanges(item.outcome)" :changes="appliedChanges(item.outcome)!" :target="item.target" :associations="associations" />
                </article>
                <Pagination v-if="content.items.length > 10" v-model:page="batchPage" :items-per-page="10" :total="content.items.length">
                  <PaginationContent class="flex items-center justify-between">
                    <p class="text-xs text-gray-500">{{ t("operationAudit.batchPage", { page: batchPage }) }}</p>
                    <div class="flex gap-1">
                      <PaginationPrevious :disabled="batchPage === 1" data-audit-batch-previous />
                      <PaginationNext :disabled="batchPage * 10 >= content.items.length" data-audit-batch-next />
                    </div>
                  </PaginationContent>
                </Pagination>
              </section>

              <section v-if="related.length && content.kind !== 'BATCH'" class="flex min-w-0 flex-col gap-2 rounded-xl border border-gray-200/80 bg-white p-4">
                <h3 class="text-xs font-semibold uppercase tracking-wider text-gray-500">{{ t("operationAudit.related") }}</h3>
                <template v-for="(value, index) in related" :key="index">
                  <RouterLink v-if="location(value)" :to="location(value)!" class="break-words text-sm text-gray-900 underline underline-offset-4">{{ associationLabel(value, t) }}</RouterLink>
                  <p v-else class="break-words text-sm text-gray-500">{{ associationLabel(value, t) }}</p>
                </template>
              </section>
            </template>
          </div>
        </SheetContent>
      </Sheet>
    </template>
  </CrudPageLayout>
</template>
