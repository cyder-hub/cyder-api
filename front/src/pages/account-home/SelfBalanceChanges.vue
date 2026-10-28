<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { ArrowRight } from "lucide-vue-next";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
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
const controller = createSelfCreditState({ transactions: (cursor, signal) => props.readQueue.run(owned => getSelfCreditChanges(cursor, owned, props.parent), signal!), generation: currentAccountGeneration,
  blocked: () => !props.open || verification.value.pending || verification.value.failed || document.visibilityState !== "visible",
}, () => { revision.value++; });
const state = computed(() => { revision.value; return { ...controller.state }; });
function close(): void { controller.clear(); emit("update:open", false); }
function amount(value: string | undefined): string { return formatPicoAmountString(value) ?? "/"; }
function delta(value: string): string { return `${BigInt(value) > 0n ? "+" : ""}${amount(value)}`; }
watch(() => props.open, open => { if (open) void controller.refresh(); else controller.clear(); });
const stopScope = onAccountScopeChange(close);
const stopVerification = onAccountVerificationChange(value => { verification.value = value; if (value.pending || value.failed) close(); });
function visibilityChanged(): void { if (document.visibilityState !== "visible") close(); }
onMounted(() => document.addEventListener("visibilitychange", visibilityChanged));
onBeforeUnmount(() => { document.removeEventListener("visibilitychange", visibilityChanged); stopScope(); stopVerification(); controller.clear(); });
</script>

<template>
  <Dialog :open="open" @update:open="value => { if (!value) close(); }">
    <DialogContent class="overflow-hidden shadow-none sm:max-w-3xl" data-self-balance-changes>
      <DialogHeader><DialogTitle>{{ t('selfHome.plan.changes') }}<span v-if="currency" class="ml-2 text-sm font-normal text-muted-foreground">{{ currency }}</span></DialogTitle></DialogHeader>
      <SelfErrorNotice v-if="state.ledgerFailed" context="query" :reason="state.ledgerReason" :title="t('selfCredit.ledgerFailed')" retry-read @retry="controller.retryPage()" />
      <p v-else-if="state.ledgerLoading" role="status" class="py-8 text-center text-sm text-muted-foreground">{{ t('common.loading') }}</p>
      <p v-else-if="state.ledger?.items.length === 0" class="py-8 text-center text-sm text-muted-foreground">{{ t('selfHome.plan.noChanges') }}</p>
      <div v-else-if="state.ledger" class="min-h-0 flex-1 overflow-y-auto text-xs">
        <div class="hidden grid-cols-[10rem_8rem_minmax(0,1fr)] gap-3 border-b py-2 text-muted-foreground sm:grid"><span>{{ t('selfCredit.postedAt') }}</span><span>{{ t('selfCredit.type') }}</span><span class="text-right">{{ t('selfHome.plan.balanceChange') }}</span></div>
        <ul class="divide-y">
          <li v-for="row in state.ledger.items" :key="row.id" class="grid gap-2 py-3 sm:grid-cols-[10rem_8rem_minmax(0,1fr)] sm:items-center sm:gap-3" data-self-balance-change>
            <div class="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 text-muted-foreground sm:contents"><span>{{ formatTimestamp(row.created_at, locale) }}</span><span>{{ t(`selfCredit.kinds.${row.kind}`) }}</span></div>
            <div class="flex min-w-0 flex-wrap items-center justify-end gap-x-2 gap-y-1 break-all tabular-nums" data-self-balance-movement><span class="text-muted-foreground">{{ amount(row.balance_before_picos) }}</span><span class="font-semibold">{{ delta(row.amount_picos) }}</span><ArrowRight class="size-3.5 shrink-0 text-muted-foreground" /><span class="font-semibold" data-self-balance-after>{{ amount(row.balance_after_picos) }}</span></div>
          </li>
        </ul>
      </div>
      <DialogFooter class="flex-row flex-wrap justify-between gap-3">
        <div v-if="state.page > 1 || state.ledger?.next_cursor" class="flex gap-2"><Button variant="outline" size="sm" :disabled="state.ledgerLoading || state.page <= 1" @click="controller.page(state.page - 1)">{{ t('selfModels.previous') }}</Button><Button variant="outline" size="sm" :disabled="state.ledgerLoading || !state.ledger?.next_cursor" @click="controller.page(state.page + 1)">{{ t('selfModels.next') }}</Button></div>
        <Button variant="outline" class="ml-auto" @click="close">{{ t('common.close') }}</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
