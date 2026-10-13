<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from "vue";
import { RouterLink, useRoute, useRouter } from "vue-router";
import { useMediaQuery } from "@vueuse/core";
import { Loader2,RefreshCw } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet";
import { Pagination, PaginationContent, PaginationNext, PaginationPrevious } from "@/components/ui/pagination";
import { Table, TableBody, TableCell, TableEmpty, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { useAppI18n, resolveIntlLocale } from "@/i18n";
import { currentAccountSubject, onAccountScopeChange } from "@/services/accountScope";
import { RouteName } from "@/router/route-names";
import { getProviderSummaryList } from "@/services/providers";
import { listOperationsEvents, getOperationsEvent, listOperationsDeliveries, getOperationsDelivery, commandOperationsEvent } from "@/services/operations";
import { OPERATIONS_RULES, OPERATIONS_LIFECYCLES, OPERATIONS_REASONS, type OperationsReason, type OperationsEventFilters } from "@/services/types/operations";
import OperationAuditFilter from "../operation-audit/OperationAuditFilter.vue";
import { createOperationsEventsState } from "./operationsEventsState";
import { operationsDeliveryMeaning, operationsEventMilestones, operationsEvidenceLocation, operationsScopeLabel } from "./operationsEventsPresentation";

const { t, locale } = useAppI18n(), route = useRoute(), router = useRouter();
const state = createOperationsEventsState({ subject: currentAccountSubject, list: listOperationsEvents, detail: getOperationsEvent, deliveries: listOperationsDeliveries, delivery: getOperationsDelivery, command: commandOperationsEvent });
const { filters, page, deliveries, selectedId, detail, deliveryDetail, loading, detailLoading, deliveriesLoading, deliveryLoading, writing, error, detailError, deliveriesError, deliveryError, commandError, blocked, receipt, pageIndex, deliveryPageIndex, canManage } = state;
const desktop = useMediaQuery("(min-width: 768px)"), providers = ref<Record<string, string>>({});
const reason = ref<OperationsReason>("INVESTIGATION"), duration = ref("3600000"), tab = ref("timeline");
const ruleChoices = OPERATIONS_RULES.map(value => ({ value, get label() { return t(`operationsSettings.ruleKinds.${value}`); } }));
const lifecycleChoices = OPERATIONS_LIFECYCLES.map(value => ({ value, get label() { return t(`operationsEvents.lifecycles.${value}`); } }));
const date = (ms: number) => new Intl.DateTimeFormat(resolveIntlLocale(locale.value), { dateStyle: "medium", timeStyle: "medium" }).format(ms);
const milestones = computed(() => detail.value ? operationsEventMilestones(detail.value) : []);
const scope = (value: NonNullable<typeof detail.value>["scope"]) => operationsScopeLabel(value, t, providers.value);
const readOnly = computed(() => writing.value || blocked.value || detailLoading.value || detailError.value || !canManage.value);
const isSilenced = computed(() => detail.value?.silence && detail.value.silence.until_ms > Date.now());
const nextPage = (value: number) => state.turnPage(value > pageIndex.value + 1 ? 1 : -1);
const nextDeliveryPage = (value: number) => state.turnPage(value > deliveryPageIndex.value + 1 ? 1 : -1, true);
function selectFilter(key: keyof OperationsEventFilters, value: string) {
  const next = { ...filters.value }; delete next[key]; if (value) Object.assign(next, { [key]: value }); void state.applyFilters(next);
}
function open(id: string) { void router.push({ name: RouteName.OperationsEventDetail, params: { id } }); }
function close() { if (writing.value) return; state.closeDetail(); void router.replace({ name: RouteName.OperationsEvents }); }
watch(() => route.params.id, id => { tab.value = "timeline"; reason.value = "INVESTIGATION"; duration.value = "3600000"; if (typeof id === "string") void state.openDetail(id); else state.closeDetail(); }, { immediate: true });
void state.loadList();
const metadata = new AbortController();
void getProviderSummaryList(metadata.signal).then(items => { if (!metadata.signal.aborted) providers.value = Object.fromEntries(items.filter(p => Number.isSafeInteger(p.id)).map(p => [String(p.id), p.name])); }).catch(() => {});
const stopScope = onAccountScopeChange(() => { metadata.abort(); providers.value = {}; reason.value = "INVESTIGATION"; duration.value = "3600000"; });
onUnmounted(() => { metadata.abort(); stopScope(); state.dispose(); });
</script>

<template>
  <div class="app-page" data-operations-events><div class="app-page-shell">
    <div class="flex justify-end"><Button variant="outline" size="sm" :disabled="loading||writing" data-events-refresh @click="state.loadList"><Loader2 v-if="loading" class="animate-spin" /><RefreshCw v-else />{{t('common.refresh')}}</Button></div>
    <div class="grid grid-cols-1 gap-3 sm:grid-cols-2 sm:max-w-2xl">
      <OperationAuditFilter id="events-rule" :label="t('operationsEvents.rule')" :all-label="t('operationsEvents.all')" :value="filters.rule ?? ''" :options="ruleChoices" :disabled="writing" @change="selectFilter('rule', $event)" />
      <OperationAuditFilter id="events-lifecycle" :label="t('operationsEvents.lifecycle')" :all-label="t('operationsEvents.all')" :value="filters.lifecycle ?? ''" :options="lifecycleChoices" :disabled="writing" @change="selectFilter('lifecycle', $event)" />
    </div>
    <p v-if="loading" role="status" class="text-sm text-muted-foreground">{{ t('operationsEvents.loading') }}</p>
    <div v-if="error" class="flex flex-wrap items-center gap-3" role="alert"><p>{{ t('operationsEvents.loadFailed') }}</p><Button variant="outline" @click="state.loadList">{{ t('operationsEvents.retry') }}</Button></div>
    <div v-else class="overflow-hidden rounded-lg border">
      <Table><TableHeader class="hidden md:table-header-group"><TableRow><TableHead>{{ t('operationsEvents.rule') }}</TableHead><TableHead>{{ t('operationsEvents.lifecycle') }}</TableHead><TableHead>{{ t('operationsEvents.occurred') }}</TableHead><TableHead class="text-right">{{ t('operationsEvents.details') }}</TableHead></TableRow></TableHeader>
        <TableBody class="block md:table-row-group">
          <TableRow v-for="event in page.items" :key="event.id" :data-event-id="event.id" class="flex flex-col px-3 py-2 md:table-row md:p-0">
            <TableCell class="whitespace-normal"><p class="font-medium">{{ t(`operationsSettings.ruleKinds.${event.rule}`) }}</p><p class="mt-1 text-xs text-muted-foreground">{{ scope(event.scope) }}</p></TableCell>
            <TableCell class="flex flex-wrap gap-2 md:table-cell"><Badge variant="secondary">{{ t(`operationsEvents.lifecycles.${event.lifecycle}`) }}</Badge><Badge v-if="event.observation !== 'FRESH'" variant="outline">{{ t(`operationsEvents.observations.${event.observation}`) }}</Badge><Badge v-if="event.silence && event.silence.until_ms > Date.now()" variant="outline">{{ t('operationsEvents.silenced') }}</Badge></TableCell>
            <TableCell class="text-xs text-muted-foreground">{{ date(event.occurred_at_ms) }}</TableCell>
            <TableCell class="text-right"><Button size="sm" variant="ghost" @click="open(event.id)">{{ t('operationsEvents.details') }}</Button></TableCell>
          </TableRow><TableEmpty v-if="!loading && !page.items.length" :colspan="4">{{ t('operationsEvents.empty') }}</TableEmpty>
        </TableBody>
      </Table>
    </div>
    <Pagination :page="pageIndex + 1" :total="pageIndex + 1 + (page.next_cursor ? 1 : 0)" :items-per-page="1" @update:page="nextPage">
      <PaginationContent class="w-full justify-between"><p class="text-sm text-muted-foreground" data-events-page>{{ t('operationsEvents.page', { page: pageIndex + 1 }) }}</p><div class="flex gap-1"><PaginationPrevious :disabled="loading || writing || pageIndex === 0" data-events-previous /><PaginationNext :disabled="loading || writing || !page.next_cursor" data-events-next /></div></PaginationContent>
    </Pagination>
  </div>
  <Sheet :open="selectedId !== null" @update:open="value => { if (!value) close(); }">
    <SheetContent :side="desktop ? 'right' : 'bottom'" class="h-[90dvh] w-full gap-0 rounded-t-lg md:h-full md:rounded-none md:max-w-2xl" data-event-detail>
      <SheetHeader class="border-b p-4 pr-12"><SheetTitle>{{ t('operationsEvents.details') }}</SheetTitle><SheetDescription>{{ t('operationsEvents.manualMeaning') }}</SheetDescription></SheetHeader>
      <div class="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto p-4 sm:p-6">
        <div class="flex justify-end"><Button variant="outline" size="sm" :disabled="detailLoading||deliveriesLoading||deliveryLoading||writing" data-event-refresh @click="state.refreshDetail"><Loader2 v-if="detailLoading||deliveriesLoading" class="animate-spin" /><RefreshCw v-else />{{t('common.refresh')}}</Button></div>
        <p v-if="detailLoading" role="status">{{ t('operationsEvents.loading') }}</p>
        <div v-if="detailError" role="alert"><p>{{ t('operationsEvents.loadFailed') }}</p><Button variant="outline" @click="state.loadDetail(true)">{{ t('operationsEvents.retry') }}</Button></div>
        <template v-if="detail">
          <div class="flex flex-col gap-2"><h2 class="font-semibold">{{ t(`operationsSettings.ruleKinds.${detail.rule}`) }}</h2><p class="text-sm text-muted-foreground">{{ scope(detail.scope) }}</p><div class="flex flex-wrap gap-2"><Badge :data-event-lifecycle="detail.lifecycle" variant="secondary">{{ t(`operationsEvents.lifecycles.${detail.lifecycle}`) }}</Badge><Badge :data-event-observation="detail.observation" variant="outline">{{ t(`operationsEvents.observations.${detail.observation}`) }}</Badge></div><p v-if="detail.observation !== 'FRESH'" class="text-sm">{{ t('operationsEvents.unknownMeaning') }}</p><p v-if="isSilenced" class="text-sm" data-event-silence>{{ t('operationsEvents.silenceUntil', { at: date(detail.silence!.until_ms) }) }}</p></div>
          <Tabs v-model="tab" class="shrink-0"><TabsList class="w-full"><TabsTrigger value="timeline">{{ t('operationsEvents.timeline') }}</TabsTrigger><TabsTrigger value="deliveries">{{ t('operationsEvents.deliveries') }}</TabsTrigger><TabsTrigger value="evidence">{{ t('operationsEvents.evidence') }}</TabsTrigger></TabsList>
            <TabsContent value="timeline" class="mt-4"><ol class="flex flex-col gap-4"><li v-for="milestone in milestones" :key="milestone.kind" class="border-l-2 pl-3"><p class="text-sm font-medium">{{ t(`operationsEvents.${milestone.kind}`) }}</p><p class="text-xs text-muted-foreground">{{ date(milestone.at) }}</p></li></ol><p class="mt-4 text-sm text-muted-foreground">{{ t('operationsEvents.occurrences', { count: detail.occurrences }) }}</p></TabsContent>
            <TabsContent value="evidence" class="mt-4"><p class="text-sm">{{ t('operationsEvents.affected', { count: detail.evidence.affected_count }) }}</p><p class="mt-2 text-xs text-muted-foreground">{{ date(detail.evidence.window_start_ms) }} – {{ date(detail.evidence.window_end_ms) }}</p><div class="mt-4 flex flex-col gap-2"><template v-for="(requestId, index) in detail.evidence.sample_requests" :key="requestId"><RouterLink v-if="operationsEvidenceLocation(requestId, currentAccountSubject())" :to="operationsEvidenceLocation(requestId, currentAccountSubject())!" class="text-sm underline" data-event-evidence>{{ t('operationsEvents.request', { index: index + 1 }) }}</RouterLink></template></div></TabsContent>
            <TabsContent value="deliveries" class="mt-4 space-y-4">
              <p class="text-sm text-muted-foreground">{{ t('operationsEvents.destinationsMeaning') }}</p>
              <p v-if="deliveriesLoading" role="status">{{ t('operationsEvents.loading') }}</p><div v-if="deliveriesError" role="alert"><p>{{ t('operationsEvents.loadFailed') }}</p><Button variant="outline" @click="state.loadDeliveries">{{ t('operationsEvents.retry') }}</Button></div>
              <ul class="divide-y"><li v-for="delivery in deliveries.items" :key="delivery.id" :data-delivery-id="delivery.id" class="flex flex-col gap-2 py-3"><div class="flex flex-wrap items-center gap-2"><span class="text-sm font-medium">{{ t(`operationsEvents.channels.${delivery.channel}`) }}</span><Badge variant="outline">{{ t(`operationsEvents.phases.${delivery.phase}`) }}</Badge><Badge v-if="delivery.state" variant="secondary">{{ t(`operationsEvents.deliveryStates.${delivery.state}`) }}</Badge></div><p class="text-sm">{{ t(`operationsEvents.meanings.${operationsDeliveryMeaning(delivery)}`) }}</p><p v-if="delivery.admission.reason" class="text-xs text-muted-foreground">{{ t(`operationsSettings.suppressions.${delivery.admission.reason}`) }}</p><Button variant="ghost" size="sm" class="self-start" @click="state.openDelivery(delivery.id)">{{ t('operationsEvents.attempts') }}</Button></li></ul>
              <p v-if="!deliveriesLoading && !deliveries.items.length" class="text-sm text-muted-foreground">{{ t('operationsEvents.noDeliveries') }}</p>
              <Pagination :page="deliveryPageIndex + 1" :total="deliveryPageIndex + 1 + (deliveries.next_cursor ? 1 : 0)" :items-per-page="1" @update:page="nextDeliveryPage"><PaginationContent class="w-full justify-between"><span class="text-sm">{{ t('operationsEvents.page', { page: deliveryPageIndex + 1 }) }}</span><div class="flex"><PaginationPrevious :disabled="deliveriesLoading || writing || deliveryPageIndex === 0" /><PaginationNext :disabled="deliveriesLoading || writing || !deliveries.next_cursor" /></div></PaginationContent></Pagination>
              <p v-if="deliveryLoading" role="status">{{ t('operationsEvents.loading') }}</p><p v-if="deliveryError" role="alert">{{ t('operationsEvents.loadFailed') }}</p>
              <section v-if="deliveryDetail" class="space-y-3 border-t pt-4" data-delivery-attempts><h3 class="font-medium">{{ t('operationsEvents.attempts') }}</h3><p class="text-sm">{{ t(`operationsEvents.meanings.${operationsDeliveryMeaning(deliveryDetail)}`) }}</p><p class="text-xs text-muted-foreground">{{ t('operationsEvents.attemptCount', { count: deliveryDetail.attempt_count }) }}</p><p v-if="!deliveryDetail.attempts.length" class="text-sm text-muted-foreground">{{ t('operationsEvents.noAttempts') }}</p><ol class="space-y-3"><li v-for="attempt in deliveryDetail.attempts" :key="attempt.id" class="border-l-2 pl-3"><p class="text-xs text-muted-foreground">{{ t('operationsEvents.attempt', { count: attempt.attempt_number }) }} · {{ date(attempt.started_at_ms) }}</p><template v-if="attempt.result"><p class="text-sm">{{ t(`operationsEvents.outcomes.${attempt.result.outcome}`) }} · {{ t(`operationsEvents.codes.${attempt.result.code}`) }}</p><p v-if="attempt.result.http_status !== null" class="text-xs">HTTP {{ attempt.result.http_status }}</p><p v-if="attempt.result.smtp_status !== null" class="text-xs">SMTP {{ attempt.result.smtp_status }}</p></template></li></ol></section>
            </TabsContent>
          </Tabs>
        </template>
        <div v-if="commandError" class="space-y-3" role="alert" data-event-command-error><p>{{ t(`operationsEvents.errors.${commandError}`) }}</p><Button v-if="blocked" variant="outline" :disabled="writing" data-event-reload @click="state.loadDetail(true)">{{ t('operationsEvents.reload') }}</Button></div>
        <div v-if="receipt" class="shrink-0 space-y-2 text-sm" role="status" data-event-receipt><p>{{ t('operationsEvents.commandSaved') }}</p><p v-for="admission in receipt.admissions" :key="admission.notification_id">{{ admission.queued ? t('operationsEvents.queued') : admission.reason ? t(`operationsSettings.suppressions.${admission.reason}`) : t('operationsEvents.meanings.notQueued') }}</p></div>
      </div>
      <div v-if="detail && canManage" class="flex shrink-0 flex-col gap-3 border-t bg-white p-4 pb-[max(1rem,env(safe-area-inset-bottom))]" data-event-actions>
        <template v-if="detail.lifecycle !== 'CLOSED_BY_CONFIGURATION'"><p class="text-xs text-muted-foreground">{{ t('operationsEvents.allTargets') }}</p><div class="grid grid-cols-1 gap-3 sm:grid-cols-2"><div class="space-y-2"><Label for="event-reason">{{ t('operationsEvents.reason') }}</Label><Select v-model="reason" :disabled="readOnly"><SelectTrigger id="event-reason" class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="value in OPERATIONS_REASONS" :key="value" :value="value">{{ t(`operationsEvents.reasons.${value}`) }}</SelectItem></SelectContent></Select></div><div v-if="detail.lifecycle === 'ACTIVE'" class="space-y-2"><Label for="event-duration">{{ t('operationsEvents.duration') }}</Label><Select v-model="duration" :disabled="readOnly"><SelectTrigger id="event-duration" class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="3600000">{{ t('operationsEvents.oneHour') }}</SelectItem><SelectItem value="14400000">{{ t('operationsEvents.fourHours') }}</SelectItem><SelectItem value="86400000">{{ t('operationsEvents.oneDay') }}</SelectItem></SelectContent></Select></div></div><div class="flex flex-wrap gap-2"><Button v-if="detail.lifecycle === 'ACTIVE'" variant="outline" :disabled="readOnly" data-event-silence-command @click="state.command('silence', reason, Number(duration))">{{ t('operationsEvents.silence') }}</Button><Button v-if="detail.lifecycle === 'ACTIVE' && detail.silence" variant="outline" :disabled="readOnly" data-event-unsilence @click="state.command('unsilence')">{{ t('operationsEvents.unsilence') }}</Button><Button variant="outline" :disabled="readOnly" data-event-resend @click="state.command('resend', reason)">{{ t('operationsEvents.resend') }}</Button></div></template>
        <Button variant="ghost" :disabled="writing" data-event-close @click="close">{{ t('common.close') }}</Button>
      </div>
    </SheetContent>
  </Sheet></div>
</template>
