<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Pagination, PaginationContent, PaginationEllipsis, PaginationFirst, PaginationItem, PaginationNext, PaginationPrevious } from "@/components/ui/pagination";
import { useAppI18n } from "@/i18n";
import { accountVerificationState, currentAccountGeneration, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { getSelfCreditCycles } from "@/services/selfCredit";
import { createInitialRead } from "@/services/initialRead";
import { createCreditCycleState } from "./creditCycleState";
import { creditMoney, creditScheduledTime } from "./creditPresentation";

const { t, locale } = useAppI18n();
const revision = ref(0), verification = ref(accountVerificationState());
const visible = computed(() => !verification.value.pending && !verification.value.failed);
const controller = createCreditCycleState({ read: getSelfCreditCycles, generation: currentAccountGeneration, blocked: () => !visible.value || document.visibilityState !== "visible" }, () => revision.value++);
const state = computed(() => { revision.value; return { ...controller.state }; });
const initialRead = createInitialRead(controller.refresh, () => !visible.value || document.visibilityState !== "visible");
const money = (amount: string, currency: "USD" | "CNY") => creditMoney(amount, currency, false, t("selfCredit.unknown"));
const time = (at: number, timezone: string) => creditScheduledTime(at, timezone, locale.value) ?? t("selfCredit.unknown");
function visibilityChanged() { if (document.visibilityState !== "visible") controller.pause(); else initialRead(); }
const stopScope = onAccountScopeChange(controller.clear);
const stopVerification = onAccountVerificationChange(value => { verification.value = value; if (!visible.value) controller.pause(); else initialRead(); });
onMounted(() => { document.addEventListener("visibilitychange", visibilityChanged); initialRead(); });
onBeforeUnmount(() => { document.removeEventListener("visibilitychange", visibilityChanged); stopScope(); stopVerification(); controller.clear(); });
defineExpose({ refresh: controller.refresh });
</script>

<template>
  <section v-if="visible" class="min-w-0 flex flex-col gap-3" data-self-credit-cycles>
    <h2 class="text-base font-semibold">{{ t("selfCredit.cycles.title") }}</h2>
    <SelfErrorNotice v-if="state.failed" context="query" :reason="state.reason" :title="t('selfCredit.cycles.failed')" retry-read @retry="controller.retry" />
    <p v-if="state.loading && !state.result" role="status" class="py-6 text-sm text-muted-foreground">{{ t("common.loading") }}</p>
    <template v-if="state.result">
      <p v-if="!state.result.items.length" class="py-6 text-sm text-muted-foreground">{{ t("selfCredit.cycles.empty") }}</p>
      <template v-else>
        <div class="divide-y divide-border md:hidden">
          <article v-for="row in state.result.items" :key="row.id" class="flex flex-col gap-2 py-3 text-sm">
            <p class="break-all font-medium">{{ row.local_cycle_key }}</p><p class="tabular-nums">{{ money(row.amount_picos, row.currency) }}</p>
            <dl class="grid grid-cols-1 gap-2 text-xs sm:grid-cols-2">
              <div><dt class="text-muted-foreground">{{ t('selfCredit.cycles.executedAt') }}</dt><dd>{{ time(row.executed_at, row.timezone) }}</dd></div>
              <div><dt class="text-muted-foreground">{{ t('selfCredit.cycles.balanceBefore') }}</dt><dd class="break-all tabular-nums">{{ money(row.balance_before_picos, row.currency) }}</dd></div>
              <div><dt class="text-muted-foreground">{{ t('selfCredit.cycles.ruleVersion') }}</dt><dd>{{ row.plan_version_id }}</dd></div>
              <div><dt class="text-muted-foreground">{{ t('selfCredit.timezone') }}</dt><dd>{{ row.timezone }}</dd></div>
              <div><dt class="text-muted-foreground">{{ t('selfCredit.cycles.bounds') }}</dt><dd>{{ time(row.starts_at, row.timezone) }} – {{ time(row.ends_at, row.timezone) }}</dd></div>
              <div><dt class="text-muted-foreground">{{ t('selfCredit.cycles.reason') }}</dt><dd>{{ t(`selfCredit.cycles.reasons.${row.execution_reason}`) }}</dd></div>
            </dl>
          </article>
        </div>
        <div class="hidden overflow-hidden rounded-lg border border-border md:block"><Table scroll><TableHeader><TableRow><TableHead>{{ t('selfCredit.cycles.executedAt') }}</TableHead><TableHead>{{ t('selfCredit.cycles.period') }}</TableHead><TableHead>{{ t('selfCredit.cycles.amount') }}</TableHead><TableHead>{{ t('selfCredit.cycles.balanceBefore') }}</TableHead><TableHead>{{ t('selfCredit.cycles.ruleVersion') }}</TableHead></TableRow></TableHeader><TableBody><TableRow v-for="row in state.result.items" :key="row.id">
          <TableCell class="whitespace-nowrap text-xs">{{ time(row.executed_at, row.timezone) }}</TableCell>
          <TableCell><Popover><PopoverTrigger as-child><Button variant="ghost" size="sm">{{ row.local_cycle_key }}</Button></PopoverTrigger><PopoverContent class="flex flex-col gap-2 text-xs"><p>{{ row.timezone }}</p><p>{{ time(row.starts_at, row.timezone) }} – {{ time(row.ends_at, row.timezone) }}</p><p>{{ t(`selfCredit.cycles.reasons.${row.execution_reason}`) }}</p></PopoverContent></Popover></TableCell>
          <TableCell class="break-all tabular-nums">{{ money(row.amount_picos, row.currency) }}</TableCell><TableCell class="break-all tabular-nums">{{ money(row.balance_before_picos, row.currency) }}</TableCell><TableCell>{{ row.plan_version_id }}</TableCell>
        </TableRow></TableBody></Table></div>
        <div v-if="state.navigationExtent > 50" class="border-t border-border pt-3"><Pagination v-slot="{ page: current }" :total="state.navigationExtent" :items-per-page="50" :page="state.page" :disabled="state.loading" :sibling-count="1" @update:page="controller.page"><PaginationContent v-slot="{ items }"><PaginationFirst /><PaginationPrevious /><template v-for="(item, index) in items" :key="index"><PaginationItem v-if="item.type === 'page'" :value="item.value" :is-active="item.value === current">{{ item.value }}</PaginationItem><PaginationEllipsis v-else :index="index" /></template><PaginationNext /></PaginationContent></Pagination></div>
      </template>
    </template>
  </section>
</template>
