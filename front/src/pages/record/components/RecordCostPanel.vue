<template>
  <section class="space-y-5 px-4 py-5 sm:px-6">
    <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
      <div>
        <h3 class="text-sm font-semibold text-gray-900">
          {{ t("recordPage.cost.title") }}
        </h3>
        <p class="mt-1 max-w-3xl text-xs leading-5 text-gray-500">
          {{ t("recordPage.cost.description") }}
        </p>
      </div>
      <Button
        class="w-full sm:w-auto"
        :disabled="historyLoading || rerateLoading || Boolean(historyError)"
        @click="openRerate"
      >
        <RefreshCw class="mr-1.5 h-4 w-4" />
        {{ t("recordPage.cost.actions.rerate") }}
      </Button>
    </div>

    <div
      v-if="runtimeLoading"
      class="flex items-center rounded-lg border border-gray-200 bg-gray-50 px-3 py-2.5 text-xs text-gray-500"
    >
      <Loader2 class="mr-2 h-4 w-4 animate-spin" />
      {{ t("recordPage.cost.runtime.loading") }}
    </div>
    <div
      v-else-if="runtimeError"
      class="flex flex-col gap-2 rounded-lg border border-amber-200 bg-amber-50 px-3 py-3 text-xs text-amber-900 sm:flex-row sm:items-center sm:justify-between"
    >
      <div>
        <p class="font-semibold">{{ t("recordPage.cost.runtime.unavailable") }}</p>
        <p class="mt-1 leading-5">{{ runtimeError }}</p>
        <p class="mt-1 leading-5">{{ t("recordPage.cost.runtime.globalHelp") }}</p>
      </div>
      <Button variant="outline" size="sm" class="w-full shrink-0 sm:w-auto" @click="$emit('retry-runtime')">
        {{ t("common.retry") }}
      </Button>
    </div>
    <div
      v-else-if="runtime"
      :class="runtimeAttention ? 'border-amber-200 bg-amber-50 text-amber-950' : 'border-emerald-200 bg-emerald-50 text-emerald-950'"
      class="rounded-lg border px-3 py-3 text-xs"
    >
      <div class="flex flex-col gap-2 sm:flex-row sm:items-start sm:justify-between">
        <div>
          <p class="font-semibold">
            {{ runtimeAttention ? t("recordPage.cost.runtime.attention") : t("recordPage.cost.runtime.healthy") }}
          </p>
          <p class="mt-1 leading-5">
            {{ t("recordPage.cost.runtime.summary", {
              lifecycle: runtime.lifecycle,
              gaps: integer(runtime.gap_total),
              permanent: integer(runtime.permanent_failures),
              exhausted: integer(runtime.retry_exhausted),
            }) }}
          </p>
        </div>
        <Badge variant="outline" class="shrink-0 bg-white/70">
          {{ t("recordPage.cost.runtime.schema", { version: runtime.evidence_schema_version }) }}
        </Badge>
      </div>
      <p class="mt-2 leading-5">{{ t("recordPage.cost.runtime.globalHelp") }}</p>
    </div>

    <div
      v-if="rerateOutcome"
      role="status"
      class="rounded-lg border border-emerald-200 bg-emerald-50 px-3 py-2.5 text-xs leading-5 text-emerald-800"
    >
      {{ t(`recordPage.cost.rerate.outcome.${rerateOutcome}`) }}
    </div>

    <div v-if="historyLoading" class="flex min-h-64 items-center justify-center rounded-lg border border-gray-200">
      <Loader2 class="mr-2 h-5 w-5 animate-spin text-gray-400" />
      <span class="text-sm text-gray-500">{{ t("recordPage.cost.loading") }}</span>
    </div>

    <div
      v-else-if="historyError"
      class="flex min-h-64 flex-col items-center justify-center rounded-lg border border-red-200 bg-red-50/40 px-5 py-10 text-center"
    >
      <CircleAlert class="h-7 w-7 text-red-500" />
      <h4 class="mt-3 text-sm font-semibold text-gray-900">
        {{ t("recordPage.cost.errors.title") }}
      </h4>
      <p class="mt-1 max-w-xl text-xs leading-5 text-gray-600">{{ historyError }}</p>
      <Button variant="outline" size="sm" class="mt-4" @click="$emit('retry')">
        <RotateCcw class="mr-1.5 h-4 w-4" />
        {{ t("common.retry") }}
      </Button>
    </div>

    <template v-else-if="history">
      <div
        v-if="!history.latest"
        class="rounded-lg border border-dashed border-gray-300 bg-gray-50 px-4 py-8 text-center"
      >
        <CircleSlash2 class="mx-auto h-7 w-7 text-gray-400" />
        <h4 class="mt-3 text-sm font-semibold text-gray-900">
          {{ t("recordPage.cost.empty.title") }}
        </h4>
        <p class="mx-auto mt-1 max-w-xl text-xs leading-5 text-gray-500">
          {{ t("recordPage.cost.empty.description") }}
        </p>
      </div>

      <template v-else>
        <section class="space-y-3 rounded-xl border border-gray-200 bg-gray-50/50 p-3 sm:p-4">
          <div class="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
            <div class="flex flex-wrap items-center gap-2">
              <h4 class="text-xs font-semibold uppercase tracking-wide text-gray-500">
                {{ t("recordPage.cost.latestSummary") }}
              </h4>
              <Badge variant="outline" :class="costStatusTone(history.latest.fact.status)">
                {{ t(`recordPage.cost.status.${history.latest.fact.status}`) }}
              </Badge>
            </div>
            <span class="font-mono text-xs text-gray-500">
              {{ t("recordPage.cost.revision", { revision: history.latest.revision }) }}
            </span>
          </div>

          <div class="grid grid-cols-1 gap-2 sm:grid-cols-2 xl:grid-cols-4">
            <SummaryValue
              :label="t('recordPage.cost.fields.calculated')"
              :value="money(history.latest.fact.calculated)"
            />
            <SummaryValue
              :label="t('recordPage.cost.fields.knownSubtotal')"
              :value="money(history.latest.fact.known_subtotal)"
              :help="t('recordPage.cost.knownSubtotalHelp')"
            />
            <SummaryValue
              :label="t('recordPage.cost.reported.title')"
              :value="reportedAmount"
              :help="reportedState"
            />
            <SummaryValue
              :label="t('recordPage.cost.comparison.title')"
              :value="comparisonValue"
              :help="comparisonHelp"
            />
          </div>
        </section>
      </template>

      <section class="rounded-lg border border-gray-200 bg-white p-3 sm:p-4">
          <div class="flex flex-col gap-2 sm:flex-row sm:items-start sm:justify-between">
            <div>
              <h4 class="text-xs font-semibold uppercase tracking-wide text-gray-500">
                {{ t("recordPage.cost.reported.title") }}
              </h4>
              <p class="mt-1 text-xs leading-5 text-gray-500">
                {{ t("recordPage.cost.reported.description") }}
              </p>
            </div>
            <Badge variant="outline">
              {{ reportedState }}
            </Badge>
          </div>
          <dl v-if="history.reported" class="mt-3 grid grid-cols-1 gap-3 text-xs sm:grid-cols-2 xl:grid-cols-4">
            <Field :label="t('recordPage.cost.fields.profile')" :value="history.reported.profile" mono />
            <Field :label="t('recordPage.cost.fields.reportedAmount')" :value="reportedAmount" mono />
            <Field :label="t('recordPage.cost.fields.rawScalar')" :value="history.reported.raw_scalar || unavailable" mono />
            <Field :label="t('recordPage.cost.fields.jsonPath')" :value="history.reported.json_path || unavailable" mono />
            <Field :label="t('recordPage.cost.fields.errorCode')" :value="history.reported.error_code || unavailable" mono />
            <Field :label="t('recordPage.cost.fields.observedAt')" :value="timestamp(history.reported.observed_at)" mono />
          </dl>
          <details v-if="history.reported?.details" class="mt-3 rounded-lg border border-gray-200">
            <summary class="cursor-pointer px-3 py-2.5 text-xs font-semibold text-gray-800">
              {{ t("recordPage.cost.reported.details") }}
            </summary>
            <div class="border-t border-gray-100 p-3">
              <dl class="grid grid-cols-1 gap-3 text-xs sm:grid-cols-3">
                <Field :label="t('recordPage.cost.fields.originalSize')" :value="integer(history.reported.details.original_size_bytes)" mono />
                <Field :label="t('recordPage.cost.fields.truncated')" :value="booleanValue(history.reported.details.truncated)" />
                <Field :label="t('recordPage.cost.fields.sha256')" :value="history.reported.details.sha256" mono break-all />
              </dl>
              <pre class="mt-3 max-h-64 overflow-auto whitespace-pre-wrap break-all rounded-md bg-gray-950 p-3 text-[11px] leading-5 text-gray-100">{{ history.reported.details.json }}</pre>
            </div>
          </details>
          <div class="mt-3 border-t border-gray-100 pt-3">
            <h5 class="text-xs font-semibold text-gray-800">
              {{ t("recordPage.cost.comparison.title") }}
            </h5>
            <dl class="mt-3 grid grid-cols-1 gap-3 text-xs sm:grid-cols-2 xl:grid-cols-4">
              <Field :label="t('recordPage.cost.fields.comparisonState')" :value="comparisonState" />
              <Field :label="t('recordPage.cost.fields.difference')" :value="comparisonDifference" mono />
              <Field :label="t('recordPage.cost.fields.differenceRatio')" :value="history.comparison.difference_ratio || unavailable" mono />
              <Field :label="t('recordPage.cost.fields.comparisonReason')" :value="comparisonReason" />
            </dl>
          </div>
      </section>

      <section class="space-y-3">
        <div class="flex items-center justify-between gap-3">
          <h4 class="text-xs font-semibold uppercase tracking-wide text-gray-500">
            {{ t("recordPage.cost.history", { count: history.history.length }) }}
          </h4>
          <span class="text-[11px] text-gray-500">
            {{ t("recordPage.cost.appendOnly") }}
          </span>
        </div>
        <p v-if="history.history.length === 0" class="rounded-lg border border-gray-200 bg-gray-50 px-3 py-4 text-xs text-gray-500">
          {{ t("recordPage.cost.empty.noRevisions") }}
        </p>
        <RecordCostRevisionCard
          v-for="revision in history.history"
          :key="revision.revision"
          :revision="revision"
          :latest="revision.revision === history.latest?.revision"
        />
      </section>
    </template>

    <Dialog v-model:open="rerateOpen" @update:open="handleRerateOpen">
      <DialogContent class="max-w-lg">
        <DialogHeader>
          <DialogTitle>{{ t("recordPage.cost.rerate.title") }}</DialogTitle>
          <DialogDescription class="leading-6">
            {{ t("recordPage.cost.rerate.description") }}
          </DialogDescription>
        </DialogHeader>
        <form class="space-y-4" @submit.prevent="submitRerate">
          <div class="space-y-1.5">
            <Label for="record-cost-rerate-reason">
              {{ t("recordPage.cost.rerate.reason") }}
            </Label>
            <textarea
              id="record-cost-rerate-reason"
              ref="reasonElement"
              v-model="reason"
              rows="5"
              :aria-invalid="Boolean(reasonError)"
              :aria-describedby="reasonError ? 'record-cost-rerate-reason-error' : 'record-cost-rerate-reason-help'"
              class="w-full resize-y rounded-md border border-gray-200 bg-white px-3 py-2 text-sm outline-none focus-visible:border-gray-500 focus-visible:ring-2 focus-visible:ring-gray-200 aria-[invalid=true]:border-red-400"
            />
            <div class="flex items-start justify-between gap-3 text-xs">
              <p id="record-cost-rerate-reason-help" class="leading-5 text-gray-500">
                {{ t("recordPage.cost.rerate.reasonHelp") }}
              </p>
              <span class="shrink-0 font-mono text-gray-400">{{ reasonLength }}/500</span>
            </div>
            <p
              v-if="reasonError"
              id="record-cost-rerate-reason-error"
              class="text-xs leading-5 text-red-600"
            >
              {{ reasonError }}
            </p>
          </div>

          <div
            v-if="rerateError"
            ref="rerateErrorElement"
            role="alert"
            tabindex="-1"
            class="rounded-lg border border-red-200 bg-red-50 px-3 py-2.5 text-xs leading-5 text-red-700 outline-none focus:ring-2 focus:ring-red-500/30"
          >
            <p>{{ rerateError }}</p>
            <p v-if="rerateUnavailable" class="mt-1 font-medium">
              {{ t("recordPage.cost.rerate.unavailableEvidence") }}
            </p>
          </div>

          <DialogFooter>
            <Button type="button" variant="ghost" :disabled="rerateLoading" @click="rerateOpen = false">
              {{ t("common.cancel") }}
            </Button>
            <Button type="submit" :disabled="rerateLoading">
              <Loader2 v-if="rerateLoading" class="mr-1.5 h-4 w-4 animate-spin" />
              {{ t("recordPage.cost.actions.confirmRerate") }}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  </section>
</template>

<script setup lang="ts">
import { computed, defineComponent, h, nextTick, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { CircleAlert, CircleSlash2, Loader2, RefreshCw, RotateCcw } from "lucide-vue-next";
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
import { Label } from "@/components/ui/label";
import type {
  CostFactHistory,
  MoneyPicos,
  RequestEvidenceRuntime,
} from "@/services/types";
import {
  costStatusTone,
  evidenceRuntimeNeedsAttention,
  formatCostInteger,
  formatCostUtc,
  formatPicoAmount,
  validateRerateReason,
} from "../composables/costPresentation";
import RecordCostRevisionCard from "./RecordCostRevisionCard.vue";

const props = defineProps<{
  historyLoading: boolean;
  historyError: string | null;
  history: CostFactHistory | null;
  runtimeLoading: boolean;
  runtimeError: string | null;
  runtime: RequestEvidenceRuntime | null;
  rerateLoading: boolean;
  rerateError: string | null;
  rerateUnavailable: boolean;
  rerateOutcome: "CREATED" | "REUSED" | null;
}>();

const emit = defineEmits<{
  retry: [];
  "retry-runtime": [];
  rerate: [reason: string];
  "clear-rerate": [];
}>();

const { t } = useI18n();
const unavailable = t("recordPage.cost.values.unavailable");
const unsafe = t("recordPage.cost.values.unsafeInteger");
const rerateOpen = ref(false);
const reason = ref("");
const reasonError = ref("");
const reasonElement = ref<HTMLTextAreaElement | null>(null);
const rerateErrorElement = ref<HTMLElement | null>(null);

const reasonLength = computed(() => [...reason.value].length);
const runtimeAttention = computed(
  () => props.runtime !== null && evidenceRuntimeNeedsAttention(props.runtime),
);
const reportedState = computed(() =>
  props.history?.reported
    ? t(`recordPage.cost.reportedState.${props.history.reported.state}`)
    : t("recordPage.cost.reportedState.MISSING"),
);
const reportedAmount = computed(() => {
  const reported = props.history?.reported;
  if (!reported || reported.amount_picos == null) return unavailable;
  return formatPicoAmount(reported.amount_picos, reported.currency_code) ?? unsafe;
});
const comparisonValue = computed(() => {
  const comparison = props.history?.comparison;
  if (!comparison) return unavailable;
  if (comparison.difference_picos == null) {
    return t(`recordPage.cost.comparison.state.${comparison.state}`);
  }
  const currency =
    props.history?.reported?.currency_code ??
    props.history?.latest?.fact.calculated?.currency ??
    props.history?.latest?.fact.known_subtotal?.currency;
  return formatPicoAmount(comparison.difference_picos, currency) ?? unsafe;
});
const comparisonState = computed(() =>
  props.history
    ? t(`recordPage.cost.comparison.state.${props.history.comparison.state}`)
    : unavailable,
);
const comparisonDifference = computed(() => {
  const comparison = props.history?.comparison;
  if (!comparison || comparison.difference_picos == null) return unavailable;
  const currency =
    props.history?.reported?.currency_code ??
    props.history?.latest?.fact.calculated?.currency ??
    props.history?.latest?.fact.known_subtotal?.currency;
  return formatPicoAmount(comparison.difference_picos, currency) ?? unsafe;
});
const comparisonReason = computed(() => {
  const reason = props.history?.comparison.reason;
  return reason
    ? t(`recordPage.cost.comparison.reason.${reason}`)
    : t("recordPage.cost.values.none");
});
const comparisonHelp = computed(() => {
  const comparison = props.history?.comparison;
  if (!comparison) return "";
  const state = t(`recordPage.cost.comparison.state.${comparison.state}`);
  if (comparison.reason) {
    return `${state} · ${t(`recordPage.cost.comparison.reason.${comparison.reason}`)}`;
  }
  return comparison.difference_ratio == null
    ? state
    : `${state} · ${t("recordPage.cost.comparison.serverRatio", { ratio: comparison.difference_ratio })}`;
});

const money = (value: MoneyPicos | null) =>
  value
    ? (formatPicoAmount(value.amount_picos, value.currency) ?? unsafe)
    : unavailable;
const integer = (value: number | null | undefined) =>
  formatCostInteger(value) ?? (value == null ? unavailable : unsafe);
const timestamp = (value: number | null | undefined) =>
  formatCostUtc(value) ?? (value == null ? unavailable : unsafe);
const booleanValue = (value: boolean) =>
  t(`recordPage.cost.values.${value ? "yes" : "no"}`);

const openRerate = async () => {
  reason.value = "";
  reasonError.value = "";
  emit("clear-rerate");
  rerateOpen.value = true;
  await nextTick();
  reasonElement.value?.focus();
};
const handleRerateOpen = (open: boolean) => {
  if (!open && !props.rerateLoading) {
    reason.value = "";
    reasonError.value = "";
    emit("clear-rerate");
  }
};
const submitRerate = async () => {
  const validation = validateRerateReason(reason.value);
  if (validation) {
    reasonError.value = t(`recordPage.cost.rerate.validation.${validation}`);
    await nextTick();
    reasonElement.value?.focus();
    return;
  }
  reasonError.value = "";
  emit("rerate", reason.value);
};

watch(
  () => props.rerateOutcome,
  (outcome) => {
    if (!outcome) return;
    rerateOpen.value = false;
    reason.value = "";
  },
);
watch(
  () => props.rerateError,
  async (error) => {
    if (!error) return;
    await nextTick();
    rerateErrorElement.value?.focus();
  },
);

const Field = defineComponent({
  props: {
    label: { type: String, required: true },
    value: { type: [String, Number], required: true },
    mono: Boolean,
    breakAll: Boolean,
  },
  setup(fieldProps) {
    return () =>
      h("div", { class: "min-w-0" }, [
        h("dt", { class: "text-[11px] text-gray-500" }, fieldProps.label),
        h(
          "dd",
          {
            class: [
              "mt-0.5 text-xs font-medium text-gray-900",
              fieldProps.mono ? "font-mono" : "",
              fieldProps.breakAll ? "break-all" : "break-words",
            ],
          },
          String(fieldProps.value),
        ),
      ]);
  },
});

const SummaryValue = defineComponent({
  props: {
    label: { type: String, required: true },
    value: { type: String, required: true },
    help: { type: String, default: "" },
  },
  setup(summaryProps) {
    return () =>
      h("dl", { class: "rounded-lg border border-gray-200 bg-white px-3 py-3" }, [
        h("dt", { class: "text-[11px] font-medium text-gray-500" }, summaryProps.label),
        h("dd", { class: "mt-1 break-all font-mono text-sm font-semibold text-gray-900" }, summaryProps.value),
        summaryProps.help
          ? h("p", { class: "mt-1 text-[10px] leading-4 text-gray-500" }, summaryProps.help)
          : null,
      ]);
  },
});
</script>
