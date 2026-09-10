<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { RouterLink } from "vue-router";
import { useI18n } from "vue-i18n";
import {
  AlertTriangle,
  ArrowDownCircle,
  CalendarClock,
  Coins,
  ExternalLink,
  Loader2,
  Pencil,
  RefreshCcw,
} from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { buildRecordCostLocation } from "@/pages/cost/composables/costContextLinks";
import { toastController } from "@/services/uiFeedback";
import type {
  AccountCurrency,
  CreditAccountSummary,
  CreditAdjustmentPayload,
  CreditAdjustmentResult,
  CreditReplenishmentPlanPayload,
  CreditTransactionKind,
} from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { normalizeError } from "@/utils/error";
import {
  formatCreditAmount,
  isCreditRevisionConflict,
} from "../composables/creditAccountState";
import { useCreditAccount } from "../composables/useCreditAccount";
import CreditAdjustmentDialog from "./CreditAdjustmentDialog.vue";
import CreditCurrencyDialog from "./CreditCurrencyDialog.vue";
import CreditPlanDialog from "./CreditPlanDialog.vue";

const props = defineProps<{
  summary: CreditAccountSummary;
}>();
const emit = defineEmits<{
  (event: "changed"): void;
}>();
const { t, locale } = useI18n();
const state = useCreditAccount();

const showAdjustment = ref(false);
const showCurrency = ref(false);
const showPlan = ref(false);
const showDisablePlan = ref(false);
const mutationBusy = ref(false);
const adjustmentIntentResetToken = ref(0);
const lastAdjustment = ref<CreditAdjustmentResult | null>(null);

const account = computed(() => state.account.value);
const plan = computed(() => account.value?.replenishment_plan ?? null);
const expectedPlanRevision = computed(
  () => account.value?.replenishment_plan_revision ?? 0,
);

watch(
  () => props.summary.id,
  (accountId) => {
    state.reset();
    lastAdjustment.value = null;
    void state.load(accountId);
  },
  { immediate: true },
);

function formatDate(value: number | null | undefined) {
  return value == null
    ? t("common.notAvailable")
    : formatTimestamp(value, locale.value) || t("common.notAvailable");
}

function transactionKindLabel(kind: CreditTransactionKind) {
  switch (kind) {
    case "OPENING_GRANT":
      return t("creditAccount.transactions.kinds.OPENING_GRANT");
    case "PERIODIC_GRANT":
      return t("creditAccount.transactions.kinds.PERIODIC_GRANT");
    case "MANUAL_ADD":
      return t("creditAccount.transactions.kinds.MANUAL_ADD");
    case "MANUAL_DEDUCT":
      return t("creditAccount.transactions.kinds.MANUAL_DEDUCT");
    case "MANUAL_SET":
      return t("creditAccount.transactions.kinds.MANUAL_SET");
    case "COST_DEBIT":
      return t("creditAccount.transactions.kinds.COST_DEBIT");
  }
}

function planModeLabel() {
  if (!plan.value) return t("creditAccount.plan.none");
  return plan.value.mode === "FIXED_GRANT"
    ? t("creditAccount.plan.modes.FIXED_GRANT")
    : t("creditAccount.plan.modes.TOP_UP_TO");
}

function intervalLabel() {
  if (!plan.value) return "";
  if (plan.value.interval === "DAILY") return t("creditAccount.plan.intervals.DAILY");
  if (plan.value.interval === "WEEKLY") return t("creditAccount.plan.intervals.WEEKLY");
  return t("creditAccount.plan.intervals.MONTHLY");
}

function mutationError(error: unknown): string {
  if (isCreditRevisionConflict(error)) return t("creditAccount.conflictReloaded");
  return t("creditAccount.mutationFailed", {
    error: normalizeError(error, t("common.unknownError")).message,
  });
}

async function handleAdjustment(payload: CreditAdjustmentPayload) {
  mutationBusy.value = true;
  try {
    lastAdjustment.value = await state.adjust(props.summary.id, payload);
    showAdjustment.value = false;
    toastController.success(t("creditAccount.adjust.success"));
    emit("changed");
  } catch (error: unknown) {
    if (isCreditRevisionConflict(error)) adjustmentIntentResetToken.value += 1;
    toastController.error(mutationError(error));
  } finally {
    mutationBusy.value = false;
  }
}

async function handleCurrency(currency: AccountCurrency) {
  if (!account.value) return;
  mutationBusy.value = true;
  try {
    await state.changeCurrency(props.summary.id, account.value.revision, currency);
    showCurrency.value = false;
    toastController.success(t("creditAccount.currencyChange.success"));
    emit("changed");
  } catch (error: unknown) {
    toastController.error(mutationError(error));
  } finally {
    mutationBusy.value = false;
  }
}

async function handlePlan(payload: CreditReplenishmentPlanPayload) {
  mutationBusy.value = true;
  try {
    await state.replacePlan(props.summary.id, payload);
    showPlan.value = false;
    toastController.success(t("creditAccount.plan.success"));
    emit("changed");
  } catch (error: unknown) {
    toastController.error(mutationError(error));
  } finally {
    mutationBusy.value = false;
  }
}

async function handleDisablePlan() {
  if (!plan.value) return;
  mutationBusy.value = true;
  try {
    await state.disablePlan(props.summary.id, plan.value.revision);
    showDisablePlan.value = false;
    toastController.success(t("creditAccount.plan.disableSuccess"));
    emit("changed");
  } catch (error: unknown) {
    toastController.error(mutationError(error));
  } finally {
    mutationBusy.value = false;
  }
}
</script>

<template>
  <section class="overflow-hidden rounded-xl border border-gray-200 bg-white">
    <div class="border-b border-gray-100 px-4 py-4">
      <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
        <div>
          <div class="flex flex-wrap items-center gap-2">
            <h3 class="text-sm font-semibold text-gray-900">
              {{ t("creditAccount.title") }}
            </h3>
            <Badge
              v-if="account"
              :class="account.status === 'OPEN' ? 'bg-gray-100 text-gray-700' : 'bg-red-50 text-red-700'"
            >
              {{ account.status === "OPEN" ? t("creditAccount.status.OPEN") : t("creditAccount.status.CLOSED") }}
            </Badge>
            <Badge v-if="account?.is_negative" class="bg-red-50 text-red-700">
              {{ t("creditAccount.negative") }}
            </Badge>
          </div>
          <p class="mt-1 text-xs leading-5 text-gray-500">
            {{ t("creditAccount.description") }}
          </p>
        </div>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          :disabled="state.accountLoading.value"
          @click="state.load(props.summary.id)"
        >
          <RefreshCcw class="mr-1.5 h-3.5 w-3.5" />
          {{ t("common.refresh") }}
        </Button>
      </div>
    </div>

    <div v-if="state.accountLoading.value && !account" class="space-y-4 p-4" aria-busy="true">
      <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
        <div v-for="index in 3" :key="index" class="h-20 animate-pulse rounded-lg bg-gray-100" />
      </div>
      <div class="h-28 animate-pulse rounded-lg bg-gray-100" />
    </div>

    <div v-else-if="state.accountError.value && !account" class="p-4">
      <div class="rounded-lg border border-red-200 bg-red-50 p-4 text-sm text-red-700">
        <p>{{ t("creditAccount.loadFailed", { error: state.accountError.value }) }}</p>
        <Button class="mt-3" size="sm" variant="outline" @click="state.load(props.summary.id)">
          {{ t("common.retry") }}
        </Button>
      </div>
    </div>

    <div v-else-if="account" class="space-y-5 p-4">
      <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
        <div class="rounded-lg border border-gray-100 bg-gray-50/70 p-3">
          <p class="text-xs text-gray-500">{{ t("creditAccount.available") }}</p>
          <p class="mt-1 break-all font-mono text-base font-semibold" :class="account.is_negative ? 'text-red-700' : 'text-gray-900'">
            {{ formatCreditAmount(account.available_amount_micros, account.currency_code, account.available_sub_micro_nonzero) }}
          </p>
        </div>
        <div class="rounded-lg border border-gray-100 bg-gray-50/70 p-3">
          <p class="text-xs text-gray-500">{{ t("creditAccount.lifetimeConsumed") }}</p>
          <p class="mt-1 break-all font-mono text-base font-semibold text-gray-900">
            {{ formatCreditAmount(account.consumed_amount_micros, account.currency_code, account.consumed_sub_micro_nonzero) }}
          </p>
        </div>
        <div class="rounded-lg border border-gray-100 bg-gray-50/70 p-3">
          <p class="text-xs text-gray-500">{{ t("creditAccount.currency") }}</p>
          <p class="mt-1 text-base font-semibold text-gray-900">{{ account.currency_code }}</p>
        </div>
      </div>

      <div
        v-if="account.available_amount_micros === 0 || account.is_negative"
        class="flex gap-2 rounded-lg border border-amber-200 bg-amber-50 px-3 py-3 text-xs leading-5 text-amber-900"
      >
        <AlertTriangle class="mt-0.5 h-4 w-4 shrink-0" />
        <span>{{ account.is_negative ? t("creditAccount.negativeWarning") : t("creditAccount.zeroBalanceWarning") }}</span>
      </div>

      <dl class="grid grid-cols-2 gap-x-4 gap-y-3 text-xs sm:grid-cols-3 lg:grid-cols-6">
        <div>
          <dt class="text-gray-400">{{ t("creditAccount.unknownExposure") }}</dt>
          <dd class="mt-1 font-medium" :class="account.unknown_exposure_count ? 'text-amber-700' : 'text-gray-700'">{{ account.unknown_exposure_count }}</dd>
        </div>
        <div>
          <dt class="text-gray-400">{{ t("creditAccount.inFlight") }}</dt>
          <dd class="mt-1 font-medium text-gray-700">{{ account.in_flight_count }}</dd>
        </div>
        <div>
          <dt class="text-gray-400">{{ t("creditAccount.nextGrant") }}</dt>
          <dd class="mt-1 font-medium text-gray-700">{{ formatDate(account.next_replenishment_at) }}</dd>
        </div>
        <div>
          <dt class="text-gray-400">{{ t("creditAccount.sourceTimestamp") }}</dt>
          <dd class="mt-1 font-medium text-gray-700">{{ formatDate(account.updated_at) }}</dd>
        </div>
        <div>
          <dt class="text-gray-400">{{ t("creditAccount.accountRevision") }}</dt>
          <dd class="mt-1 font-mono text-gray-700">{{ account.revision }}</dd>
        </div>
        <div>
          <dt class="text-gray-400">{{ t("creditAccount.balanceRevision") }}</dt>
          <dd class="mt-1 font-mono text-gray-700">{{ account.balance_revision }}</dd>
        </div>
      </dl>

      <div class="rounded-lg border border-gray-200 p-3.5">
        <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
          <div>
            <div class="flex flex-wrap items-center gap-2">
              <CalendarClock class="h-4 w-4 text-gray-400" />
              <h4 class="text-sm font-semibold text-gray-900">{{ t("creditAccount.plan.title") }}</h4>
              <Badge v-if="plan" :class="plan.enabled ? 'bg-gray-100 text-gray-700' : 'bg-amber-50 text-amber-700'">
                {{ plan.enabled ? t("creditAccount.plan.enabled") : t("creditAccount.plan.disabled") }}
              </Badge>
            </div>
            <p class="mt-1.5 text-xs leading-5 text-gray-500">
              {{ planModeLabel() }}<template v-if="plan"> · {{ intervalLabel() }}</template>
            </p>
          </div>
          <div v-if="account.status === 'OPEN'" class="flex w-full flex-col gap-2 sm:w-auto sm:flex-row">
            <Button variant="outline" size="sm" class="w-full sm:w-auto" @click="showPlan = true">
              <Pencil class="mr-1.5 h-3.5 w-3.5" />
              {{ plan ? t("creditAccount.plan.edit") : t("creditAccount.plan.create") }}
            </Button>
            <Button v-if="plan?.enabled" variant="ghost" size="sm" class="w-full text-red-600 sm:w-auto" @click="showDisablePlan = true">
              {{ t("creditAccount.plan.disable") }}
            </Button>
          </div>
        </div>
        <dl v-if="plan" class="mt-3 grid grid-cols-1 gap-3 border-t border-gray-100 pt-3 text-xs sm:grid-cols-3">
          <div>
            <dt class="text-gray-400">{{ t("creditAccount.plan.amount") }}</dt>
            <dd class="mt-1 font-mono text-gray-700">
              <template v-if="plan.mode === 'FIXED_GRANT'">
                {{ t("creditAccount.plan.grantShort") }} {{ formatCreditAmount(plan.grant_amount_micros ?? 0, account.currency_code, plan.amount_sub_micro_nonzero) }} ·
                {{ t("creditAccount.plan.capShort") }} {{ formatCreditAmount(plan.cap_amount_micros ?? 0, account.currency_code, plan.cap_sub_micro_nonzero) }}
              </template>
              <template v-else>
                {{ t("creditAccount.plan.targetShort") }} {{ formatCreditAmount(plan.target_amount_micros ?? 0, account.currency_code, plan.amount_sub_micro_nonzero) }}
              </template>
            </dd>
          </div>
          <div>
            <dt class="text-gray-400">{{ t("creditAccount.plan.timezone") }}</dt>
            <dd class="mt-1 text-gray-700">{{ account.replenishment_timezone }}</dd>
          </div>
          <div>
            <dt class="text-gray-400">{{ t("creditAccount.plan.nextScheduled") }}</dt>
            <dd class="mt-1 text-gray-700">{{ formatDate(plan.next_scheduled_at) }}</dd>
          </div>
        </dl>
        <p v-else class="mt-3 border-t border-gray-100 pt-3 text-xs text-gray-500">
          {{ t("creditAccount.plan.noPlan", { timezone: account.replenishment_timezone }) }}
        </p>
      </div>

      <div v-if="account.status === 'OPEN'" class="grid grid-cols-1 gap-2 sm:grid-cols-2">
        <Button class="w-full" @click="showAdjustment = true">
          <Coins class="mr-1.5 h-4 w-4" />
          {{ t("creditAccount.adjust.title") }}
        </Button>
        <Button variant="outline" class="w-full" @click="showCurrency = true">
          {{ t("creditAccount.currencyChange.title") }}
        </Button>
      </div>

      <div v-if="lastAdjustment" class="rounded-lg border border-gray-200 bg-gray-50 p-3.5">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <p class="text-xs font-semibold text-gray-900">{{ t("creditAccount.adjust.receiptTitle") }}</p>
          <Badge variant="secondary" class="font-mono text-xs">
            {{ lastAdjustment.created ? t("creditAccount.adjust.receiptCreated") : t("creditAccount.adjust.receiptReplayed") }}
          </Badge>
        </div>
        <dl class="mt-3 grid grid-cols-1 gap-3 text-xs sm:grid-cols-3">
          <div>
            <dt class="text-gray-400">{{ t("creditAccount.adjust.appliedDelta") }}</dt>
            <dd class="mt-1 font-mono text-gray-800">{{ formatCreditAmount(lastAdjustment.receipt.applied_delta_micros, account.currency_code, lastAdjustment.receipt.applied_delta_sub_micro_nonzero) }}</dd>
          </div>
          <div>
            <dt class="text-gray-400">{{ t("creditAccount.adjust.resultingBalance") }}</dt>
            <dd class="mt-1 font-mono text-gray-800">{{ formatCreditAmount(lastAdjustment.receipt.resulting_available_amount_micros, account.currency_code, lastAdjustment.receipt.resulting_available_sub_micro_nonzero) }}</dd>
          </div>
          <div>
            <dt class="text-gray-400">{{ t("creditAccount.adjust.balanceRevision") }}</dt>
            <dd class="mt-1 font-mono text-gray-800">{{ lastAdjustment.receipt.balance_revision }}</dd>
          </div>
        </dl>
        <p class="mt-3 text-xs text-gray-600">{{ lastAdjustment.receipt.reason }}</p>
        <p class="mt-1 break-all font-mono text-[11px] text-gray-400">{{ lastAdjustment.receipt.operation_id }}</p>
      </div>

      <div class="border-t border-gray-100 pt-5">
        <div class="flex items-center justify-between gap-3">
          <div>
            <h4 class="text-sm font-semibold text-gray-900">{{ t("creditAccount.transactions.title") }}</h4>
            <p class="mt-1 text-xs text-gray-500">{{ t("creditAccount.transactions.description") }}</p>
          </div>
          <ArrowDownCircle class="h-5 w-5 text-gray-300" />
        </div>

        <div v-if="state.transactionsLoading.value && !state.transactions.value.length" class="mt-3 space-y-2" aria-busy="true">
          <div v-for="index in 3" :key="index" class="h-16 animate-pulse rounded-lg bg-gray-100" />
        </div>
        <div v-else-if="state.transactionsError.value && !state.transactions.value.length" class="mt-3 rounded-lg border border-red-200 bg-red-50 p-3 text-sm text-red-700">
          <p>{{ t("creditAccount.transactions.loadFailed", { error: state.transactionsError.value }) }}</p>
          <Button variant="outline" size="sm" class="mt-2" @click="state.loadTransactions(props.summary.id)">{{ t("common.retry") }}</Button>
        </div>
        <div v-else-if="!state.transactions.value.length" class="mt-3 rounded-lg border border-dashed border-gray-200 px-4 py-8 text-center text-sm text-gray-500">
          {{ t("creditAccount.transactions.empty") }}
        </div>
        <div v-else class="mt-3 divide-y divide-gray-100 rounded-lg border border-gray-200">
          <article v-for="transaction in state.transactions.value" :key="transaction.id" class="p-3">
            <div class="flex items-start justify-between gap-3">
              <div class="min-w-0">
                <p class="text-xs font-medium text-gray-900">{{ transactionKindLabel(transaction.kind) }}</p>
                <p v-if="transaction.reason" class="mt-1 truncate text-xs text-gray-500" :title="transaction.reason">{{ transaction.reason }}</p>
                <p v-else class="mt-1 text-xs text-gray-400">{{ t("creditAccount.transactions.noReason") }}</p>
                <p v-if="transaction.replenishment_cycle_id" class="mt-1 text-xs text-gray-500">{{ t("creditAccount.transactions.cycle", { id: transaction.replenishment_cycle_id }) }}</p>
              </div>
              <p class="shrink-0 font-mono text-xs font-semibold" :class="transaction.amount_micros < 0 ? 'text-red-700' : 'text-gray-900'">
                {{ formatCreditAmount(transaction.amount_micros, account.currency_code, transaction.amount_sub_micro_nonzero) }}
              </p>
            </div>
            <div class="mt-2 flex flex-wrap items-center justify-between gap-2 text-[11px] text-gray-400">
              <span>{{ formatDate(transaction.created_at) }}</span>
              <RouterLink v-if="transaction.request_id" :to="buildRecordCostLocation(transaction.request_id)" class="inline-flex items-center font-medium text-gray-700 underline-offset-2 hover:underline">
                {{ t("creditAccount.transactions.viewRecordCost") }}
                <ExternalLink class="ml-1 h-3 w-3" />
              </RouterLink>
            </div>
          </article>
        </div>
        <div v-if="state.nextCursor.value || (state.transactionsError.value && state.transactions.value.length)" class="mt-3">
          <Button
            variant="outline"
            size="sm"
            class="w-full"
            :disabled="state.transactionsLoading.value"
            @click="state.loadTransactions(props.summary.id, true)"
          >
            <Loader2 v-if="state.transactionsLoading.value" class="mr-1.5 h-3.5 w-3.5 animate-spin" />
            {{ state.transactionsError.value ? t("common.retry") : t("creditAccount.transactions.loadMore") }}
          </Button>
        </div>
      </div>
    </div>

    <CreditAdjustmentDialog
      v-if="account"
      v-model:open="showAdjustment"
      :currency="account.currency_code"
      :busy="mutationBusy"
      :intent-reset-token="adjustmentIntentResetToken"
      @submit="handleAdjustment"
    />
    <CreditCurrencyDialog
      v-if="account"
      v-model:open="showCurrency"
      :currency="account.currency_code"
      :busy="mutationBusy"
      @submit="handleCurrency"
    />
    <CreditPlanDialog
      v-if="account"
      v-model:open="showPlan"
      :currency="account.currency_code"
      :timezone="account.replenishment_timezone"
      :plan="plan"
      :expected-revision="expectedPlanRevision"
      :busy="mutationBusy"
      @submit="handlePlan"
    />

    <Dialog v-model:open="showDisablePlan">
      <DialogContent class="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{{ t("creditAccount.plan.disableTitle") }}</DialogTitle>
          <DialogDescription>{{ t("creditAccount.plan.disableDescription") }}</DialogDescription>
        </DialogHeader>
        <DialogFooter>
          <Button variant="ghost" :disabled="mutationBusy" @click="showDisablePlan = false">{{ t("common.cancel") }}</Button>
          <Button variant="destructive" :disabled="mutationBusy" @click="handleDisablePlan">
            {{ mutationBusy ? t("common.saving") : t("creditAccount.plan.disable") }}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  </section>
</template>
