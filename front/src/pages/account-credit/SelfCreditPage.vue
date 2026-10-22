<script setup lang="ts">
import SelfCreditCycles from "./SelfCreditCycles.vue";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useRouter } from "vue-router";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Pagination, PaginationContent, PaginationEllipsis, PaginationFirst, PaginationItem, PaginationNext, PaginationPrevious } from "@/components/ui/pagination";
import { useAppI18n } from "@/i18n";
import { RouteName } from "@/router/route-names";
import { accountVerificationState, currentAccountGeneration, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { getSelfCreditSummary, getSelfCreditTransactions } from "@/services/selfCredit";
import { beginPageMeasurement } from "@/services/performance";
import { createInitialRead } from "@/services/initialRead";
import { Loader2, RefreshCw } from "lucide-vue-next";
import type { SelfCreditTransaction } from "@/services/types/selfCredit";
import { formatTimestamp } from "@/utils/datetime";
import { createSelfCreditState } from "./creditState";
import { creditMoney, creditNegative, creditRecordQuery, creditScheduledTime } from "./creditPresentation";

const { t, locale } = useAppI18n();
const router = useRouter();
const cycleHistory = ref<InstanceType<typeof SelfCreditCycles> | null>(null);
const revision = ref(0);
const verification = ref(accountVerificationState());
const controller = createSelfCreditState({ summary: getSelfCreditSummary, transactions: getSelfCreditTransactions,
  beginMeasurement: () => beginPageMeasurement("SELF_CREDIT"),
  generation: currentAccountGeneration, blocked: () => verification.value.pending || verification.value.failed || document.visibilityState !== "visible" }, () => { revision.value++; });
const state = computed(() => { revision.value; return { ...controller.state }; });
const visible = computed(() => !verification.value.pending && !verification.value.failed);
const summary = computed(() => visible.value ? state.value.summary : null);
const ledger = computed(() => visible.value ? state.value.ledger : null);
const plan = computed(() => summary.value?.plan ?? null);
const negative = computed(() => summary.value ? creditNegative(summary.value) : false);
const browserTimezone = Intl.DateTimeFormat().resolvedOptions().timeZone;
const money = (value: string, currency: "USD" | "CNY", signed = false) => creditMoney(value, currency, signed, t("selfCredit.unknown"));
function nextSchedule(): string {
  if (plan.value === null || plan.value.next_scheduled_at === null) return t("selfCredit.unknown");
  return creditScheduledTime(plan.value.next_scheduled_at, plan.value.timezone, locale.value) ?? t("selfCredit.unknown");
}
function records(row: SelfCreditTransaction): void { const query = creditRecordQuery(row); if (query) void router.push({ name: RouteName.SelfRecords, query }); }
async function refreshAll() { await Promise.all([controller.refresh(), cycleHistory.value?.refresh()]); }
function stop(): void {controller.pause();}
const initialRead=createInitialRead(controller.refresh,()=>!visible.value||document.visibilityState!=="visible");
function visibilityChanged(): void {if(document.visibilityState!=="visible")stop();else initialRead();}
function clearScope(): void { stop(); controller.clear(); }
const stopScope = onAccountScopeChange(clearScope);
const stopVerification = onAccountVerificationChange((value) => { verification.value = value; if (value.pending || value.failed) stop(); else initialRead(); });
onMounted(() => { document.addEventListener("visibilitychange", visibilityChanged);initialRead(); });
onBeforeUnmount(() => { document.removeEventListener("visibilitychange", visibilityChanged); stopScope(); stopVerification(); clearScope(); });
</script>

<template>
  <div class="app-page" data-self-credit><div class="app-page-shell space-y-6">
    <p v-if="!visible" role="status" class="py-10 text-center text-sm text-gray-500">{{ t("common.loading") }}</p>
    <template v-else>
      <div class="flex justify-end"><Button variant="outline" size="sm" :disabled="state.summaryLoading||state.ledgerLoading" data-self-refresh @click="refreshAll"><Loader2 v-if="state.summaryLoading||state.ledgerLoading" class="animate-spin" /><RefreshCw v-else />{{t('common.refresh')}}</Button></div>
      <SelfErrorNotice v-if="state.summaryFailed" context="query" :reason="state.summaryReason" :title="t('selfCredit.summaryFailed')" retry-read @retry="controller.summary" />
      <p v-if="state.summaryLoading && !summary" role="status" class="py-8 text-center text-sm text-gray-500">{{ t("common.loading") }}</p>
      <section v-if="summary" class="space-y-5 border-b border-gray-100 pb-5" data-self-credit-summary>
        <div class="flex flex-wrap items-start justify-between gap-3"><div><h2 class="text-sm text-gray-500">{{ t("selfCredit.balance") }}</h2><p class="mt-2 break-all text-2xl font-semibold tracking-tight tabular-nums">{{ money(summary.balance_picos, summary.currency) }}</p><p class="mt-2 text-xs text-gray-500">{{ t("selfCredit.asOf", { time: formatTimestamp(summary.as_of_ms, locale) }) }}</p></div><Popover><PopoverTrigger as-child><Button variant="ghost" size="sm">{{ t("selfCredit.help") }}</Button></PopoverTrigger><PopoverContent class="w-80 space-y-2 text-sm text-gray-600"><p>{{ t("selfCredit.balanceHelp") }}</p><p>{{ t("selfCredit.postingHelp") }}</p><p>{{ t("selfCredit.scheduleHelp") }}</p></PopoverContent></Popover></div>
        <p v-if="negative" role="status" class="text-sm text-gray-600" data-self-credit-negative>{{ t("selfCredit.negative") }}</p>
        <div><div class="flex flex-wrap items-center gap-2"><h2 class="text-base font-semibold">{{ t("selfCredit.plan") }}</h2><Badge v-if="plan" variant="outline">{{ plan.enabled ? t("selfCredit.enabled") : t("selfCredit.disabled") }}</Badge></div><p v-if="!plan" class="mt-3 text-sm text-gray-500">{{ t("selfCredit.noPlan") }}</p><dl v-else class="mt-3 grid gap-x-6 gap-y-3 text-sm sm:grid-cols-2 lg:grid-cols-3">
          <div><dt class="text-xs text-gray-500">{{ t("selfCredit.mode") }}</dt><dd class="mt-1">{{ t(`selfCredit.modes.${plan.mode}`) }}</dd></div>
          <div><dt class="text-xs text-gray-500">{{ plan.mode === 'FIXED_GRANT' ? t("selfCredit.grant") : t("selfCredit.target") }}</dt><dd class="mt-1 break-all tabular-nums">{{ money(plan.amount_picos, summary.currency) }}</dd></div>
          <div v-if="plan.mode === 'FIXED_GRANT'"><dt class="text-xs text-gray-500">{{ t("selfCredit.cap") }}</dt><dd class="mt-1 break-all tabular-nums">{{ plan.cap_amount_picos === null ? t("creditAccount.plan.noCap") : money(plan.cap_amount_picos, summary.currency) }}</dd></div>
          <div><dt class="text-xs text-gray-500">{{ t("selfCredit.interval") }}</dt><dd class="mt-1">{{ t(`selfCredit.intervals.${plan.interval}`) }}</dd></div>
          <div><dt class="text-xs text-gray-500">{{ t("selfCredit.timezone") }}</dt><dd class="mt-1">{{ plan.timezone }}</dd></div>
          <div v-if="plan.next_scheduled_at !== null"><dt class="text-xs text-gray-500">{{ t("selfCredit.nextSchedule") }}</dt><dd class="mt-1">{{ nextSchedule() }}</dd><dd class="mt-1 text-xs text-gray-500">{{ t("selfCredit.pendingSchedule") }}</dd></div>
        </dl></div>
      </section>
      <Tabs default-value="ledger" class="min-w-0">
        <TabsList><TabsTrigger value="ledger">{{ t("selfCredit.ledger") }}</TabsTrigger><TabsTrigger value="cycles">{{ t("selfCredit.cycles.title") }}</TabsTrigger></TabsList>
        <TabsContent value="ledger">
      <section class="min-w-0 space-y-3" data-self-credit-ledger>
        <div class="flex flex-wrap items-start justify-between gap-3"><h2 class="text-base font-semibold">{{ t("selfCredit.ledger") }}</h2><span class="text-xs text-gray-500">{{ t("selfCredit.postingTimezone", { timezone: browserTimezone }) }}</span></div>
        <SelfErrorNotice v-if="state.ledgerFailed" context="query" :reason="state.ledgerReason" :title="t('selfCredit.ledgerFailed')" retry-read @retry="controller.retryPage" />
        <p v-if="state.ledgerLoading && !ledger" role="status" class="py-8 text-center text-sm text-gray-500">{{ t("common.loading") }}</p>
        <template v-if="ledger">
          <p class="text-xs text-gray-500">{{ t("selfCredit.seriesCutoff", { time: formatTimestamp(ledger.as_of_ms, locale) }) }}</p>
          <p v-if="ledger.items.length === 0" class="py-10 text-center text-sm text-gray-500">{{ t("selfCredit.noTransactions") }}</p>
          <template v-else>
            <div class="divide-y divide-gray-100 md:hidden"><div v-for="row in ledger.items" :key="row.id" class="space-y-2 py-3"><div class="flex items-start justify-between gap-3"><span class="text-sm font-medium">{{ t(`selfCredit.kinds.${row.kind}`) }}</span><span class="break-all text-right text-sm font-medium tabular-nums">{{ money(row.amount_picos, row.currency, true) }}</span></div><p class="text-xs text-gray-500">{{ formatTimestamp(row.created_at, locale) }}</p><Button v-if="creditRecordQuery(row)" variant="ghost" size="sm" @click="records(row)">{{ t("selfCredit.request") }}</Button><p v-else-if="row.kind === 'COST_DEBIT'" class="text-xs text-gray-500">{{ t("selfCredit.requestUnavailable") }}</p><p v-if="row.cycle" class="text-xs text-gray-500">{{ t("selfCredit.cycle", { cycle: row.cycle.local_cycle_key }) }}</p></div></div>
            <div class="hidden overflow-hidden rounded-lg border border-gray-200 md:block"><Table scroll><TableHeader><TableRow class="bg-gray-50/80"><TableHead>{{ t("selfCredit.postedAt") }}</TableHead><TableHead>{{ t("selfCredit.type") }}</TableHead><TableHead>{{ t("selfCredit.change") }}</TableHead><TableHead>{{ t("selfCredit.source") }}</TableHead></TableRow></TableHeader><TableBody><TableRow v-for="row in ledger.items" :key="row.id"><TableCell class="whitespace-nowrap text-xs">{{ formatTimestamp(row.created_at, locale) }}</TableCell><TableCell>{{ t(`selfCredit.kinds.${row.kind}`) }}</TableCell><TableCell class="break-all font-medium tabular-nums">{{ money(row.amount_picos, row.currency, true) }}</TableCell><TableCell><Button v-if="creditRecordQuery(row)" variant="ghost" size="sm" @click="records(row)">{{ t("selfCredit.request") }}</Button><span v-else-if="row.kind === 'COST_DEBIT'" class="text-xs text-gray-500">{{ t("selfCredit.requestUnavailable") }}</span><span v-if="row.cycle" class="text-xs text-gray-500">{{ t("selfCredit.cycle", { cycle: row.cycle.local_cycle_key }) }}</span></TableCell></TableRow></TableBody></Table></div>
            <div v-if="state.navigationExtent > 50" class="space-y-2 border-t border-gray-100 pt-3"><p class="text-xs text-gray-500">{{ t("selfCredit.page", { page: state.page }) }}</p><Pagination v-slot="{ page: current }" :total="state.navigationExtent" :items-per-page="50" :page="state.page" :disabled="state.ledgerLoading" :sibling-count="1" @update:page="controller.page"><PaginationContent v-slot="{ items }"><PaginationFirst /><PaginationPrevious /><template v-for="(item, index) in items" :key="index"><PaginationItem v-if="item.type === 'page'" :value="item.value" :is-active="item.value === current">{{ item.value }}</PaginationItem><PaginationEllipsis v-else :index="index" /></template><PaginationNext /></PaginationContent></Pagination></div>
          </template>
        </template>
      </section>
        </TabsContent>
        <TabsContent value="cycles"><SelfCreditCycles ref="cycleHistory" /></TabsContent>
      </Tabs>
    </template>
  </div></div>
</template>
