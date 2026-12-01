<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { ArrowRight, History } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Skeleton } from "@/components/ui/skeleton";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { useAppI18n } from "@/i18n";
import { accountVerificationState, currentAccountGeneration, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { getSelfCreditChanges } from "@/services/selfCredit";
import { formatPicoAmountString } from "@/utils/exactAmounts";
import { formatTimestamp } from "@/utils/datetime";
import { createSelfCreditState } from "@/pages/account-credit/creditState";
import type { PersonalReadQueue } from "../personalRead";

const props = defineProps<{ open: boolean; currency?: string; readQueue: PersonalReadQueue; parent?: string }>();
const emit = defineEmits<{ "update:open": [value: boolean] }>();
const { t, locale } = useAppI18n();
const revision = ref(0);
const verification = ref(accountVerificationState());
const controller = createSelfCreditState(
  {
    transactions: (cursor, signal) => props.readQueue.run((owned) => getSelfCreditChanges(cursor, owned, props.parent), signal!),
    generation: currentAccountGeneration,
    blocked: () => !props.open || verification.value.pending || verification.value.failed || document.visibilityState !== "visible",
  },
  () => {
    revision.value++;
  },
);
const state = computed(() => {
  revision.value;
  return { ...controller.state };
});

function close(): void {
  controller.clear();
  emit("update:open", false);
}
function amount(value: string | undefined): string {
  return formatPicoAmountString(value) ?? "/";
}
function delta(value: string): string {
  return `${BigInt(value) > 0n ? "+" : ""}${amount(value)}`;
}
function isPositive(value: string): boolean {
  try {
    return BigInt(value) > 0n;
  } catch {
    return false;
  }
}

watch(
  () => props.open,
  (open) => {
    if (open) void controller.refresh();
    else controller.clear();
  },
);
const stopScope = onAccountScopeChange(close);
const stopVerification = onAccountVerificationChange((value) => {
  verification.value = value;
  if (value.pending || value.failed) close();
});
function visibilityChanged(): void {
  if (document.visibilityState !== "visible") close();
}
onMounted(() => document.addEventListener("visibilitychange", visibilityChanged));
onBeforeUnmount(() => {
  document.removeEventListener("visibilitychange", visibilityChanged);
  stopScope();
  stopVerification();
  controller.clear();
});
</script>

<template>
  <Dialog :open="open" @update:open="value => { if (!value) close(); }">
    <DialogContent
      class="flex max-h-[85dvh] flex-col gap-0 overflow-hidden border-gray-200/90 p-0 [padding-bottom:0] shadow-sm sm:max-w-3xl sm:gap-0 sm:p-0 sm:[padding-bottom:0]"
      data-self-balance-changes
    >
      <DialogHeader class="border-b border-gray-100 px-5 py-4 pr-12 sm:px-6">
        <DialogTitle class="flex items-center gap-2 text-base font-semibold text-gray-900">
          <span>{{ t('selfHome.plan.changes') }}</span>
          <Badge v-if="currency" variant="secondary" class="font-mono text-[11px] font-medium">
            {{ currency }}
          </Badge>
        </DialogTitle>
      </DialogHeader>

      <div class="flex min-h-[15rem] flex-1 flex-col overflow-hidden">
        <div v-if="state.ledgerFailed" class="p-5 sm:p-6">
          <SelfErrorNotice
            context="query"
            :reason="state.ledgerReason"
            :title="t('selfCredit.ledgerFailed')"
            retry-read
            @retry="controller.retryPage()"
          />
        </div>

        <div v-else-if="state.ledgerLoading" role="status" class="flex-1 overflow-y-auto text-xs">
          <span class="sr-only">{{ t('common.loading') }}</span>
          <div
            class="hidden grid-cols-[10.5rem_8.5rem_minmax(0,1fr)] gap-3 border-b border-gray-100 bg-gray-50/70 px-5 py-2 text-[11px] font-medium uppercase tracking-wider text-gray-500 sm:grid sm:px-6"
          >
            <span>{{ t('selfCredit.postedAt') }}</span>
            <span>{{ t('selfCredit.type') }}</span>
            <span class="text-right">{{ t('selfHome.plan.balanceChange') }}</span>
          </div>
          <div class="divide-y divide-gray-100">
            <div
              v-for="index in 4"
              :key="index"
              class="grid gap-2 px-5 py-3.5 sm:grid-cols-[10.5rem_8.5rem_minmax(0,1fr)] sm:items-center sm:gap-3 sm:px-6"
            >
              <Skeleton class="h-4 w-32" />
              <Skeleton class="h-4 w-20" />
              <Skeleton class="ml-auto h-4 w-36" />
            </div>
          </div>
        </div>

        <div
          v-else-if="state.ledger?.items.length === 0"
          class="flex flex-1 flex-col items-center justify-center px-6 py-12 text-center"
        >
          <History class="h-9 w-9 stroke-1 text-gray-300" aria-hidden="true" />
          <p class="mt-2.5 text-sm font-medium text-gray-500">{{ t('selfHome.plan.noChanges') }}</p>
        </div>

        <div v-else-if="state.ledger" class="min-h-0 flex-1 overflow-y-auto text-xs">
          <div
            class="sticky top-0 z-10 hidden grid-cols-[10.5rem_8.5rem_minmax(0,1fr)] gap-3 border-b border-gray-200/80 bg-gray-50/95 px-5 py-2 text-[11px] font-medium uppercase tracking-wider text-gray-500 sm:grid sm:px-6"
          >
            <span>{{ t('selfCredit.postedAt') }}</span>
            <span>{{ t('selfCredit.type') }}</span>
            <span class="text-right">{{ t('selfHome.plan.balanceChange') }}</span>
          </div>
          <ul class="divide-y divide-gray-100">
            <li
              v-for="row in state.ledger.items"
              :key="row.id"
              class="grid gap-1.5 px-5 py-3.5 transition-colors hover:bg-gray-50/70 sm:grid-cols-[10.5rem_8.5rem_minmax(0,1fr)] sm:items-center sm:gap-3 sm:px-6"
              data-self-balance-change
            >
              <div class="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 sm:contents">
                <span class="text-gray-500 tabular-nums">{{ formatTimestamp(row.created_at, locale) }}</span>
                <span class="font-medium text-gray-700">{{ t(`selfCredit.kinds.${row.kind}`) }}</span>
              </div>
              <div
                class="flex min-w-0 flex-wrap items-center justify-end gap-x-2 gap-y-1 break-all tabular-nums"
                data-self-balance-movement
              >
                <span class="text-gray-400">{{ amount(row.balance_before_picos) }}</span>
                <span
                  class="font-semibold"
                  :class="isPositive(row.amount_picos) ? 'text-emerald-700' : 'text-gray-900'"
                >
                  {{ delta(row.amount_picos) }}
                </span>
                <ArrowRight class="size-3 shrink-0 text-gray-400" aria-hidden="true" />
                <span class="font-semibold text-gray-900" data-self-balance-after>
                  {{ amount(row.balance_after_picos) }}
                </span>
              </div>
            </li>
          </ul>
        </div>
      </div>

      <DialogFooter class="flex-row flex-wrap items-center justify-between gap-3 border-t border-gray-100 bg-gray-50/50 px-5 py-3.5 sm:px-6">
        <div v-if="state.page > 1 || state.ledger?.next_cursor" class="flex gap-2">
          <Button
            variant="outline"
            size="sm"
            class="bg-white"
            :disabled="state.ledgerLoading || state.page <= 1"
            @click="controller.page(state.page - 1)"
          >
            {{ t('selfModels.previous') }}
          </Button>
          <Button
            variant="outline"
            size="sm"
            class="bg-white"
            :disabled="state.ledgerLoading || !state.ledger?.next_cursor"
            @click="controller.page(state.page + 1)"
          >
            {{ t('selfModels.next') }}
          </Button>
        </div>
        <Button variant="outline" size="sm" class="ml-auto bg-white" @click="close">{{ t('common.close') }}</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
