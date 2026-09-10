<template>
  <section class="space-y-5 px-4 py-5 sm:px-6">
    <div>
      <h3 class="text-sm font-semibold text-gray-900">
        {{ t("recordPage.cost.title") }}
      </h3>
      <p class="mt-1 max-w-3xl text-xs leading-5 text-gray-500">
        {{ t("recordPage.cost.description") }}
      </p>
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

    <div v-if="loading" class="flex min-h-64 items-center justify-center rounded-lg border border-gray-200">
      <Loader2 class="mr-2 h-5 w-5 animate-spin text-gray-400" />
      <span class="text-sm text-gray-500">{{ t("recordPage.cost.loading") }}</span>
    </div>

    <div
      v-else-if="error"
      class="flex min-h-64 flex-col items-center justify-center rounded-lg border border-red-200 bg-red-50/40 px-5 py-10 text-center"
    >
      <CircleAlert class="h-7 w-7 text-red-500" />
      <h4 class="mt-3 text-sm font-semibold text-gray-900">
        {{ t("recordPage.cost.errors.title") }}
      </h4>
      <p class="mt-1 max-w-xl text-xs leading-5 text-gray-600">{{ error }}</p>
      <Button variant="outline" size="sm" class="mt-4" @click="$emit('retry')">
        <RotateCcw class="mr-1.5 h-4 w-4" />
        {{ t("common.retry") }}
      </Button>
    </div>

    <template v-else-if="view">
      <div
        v-if="!view.local"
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
        <section class="space-y-4 rounded-xl border border-gray-200 bg-gray-50/50 p-3 sm:p-4">
          <div class="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
            <div class="flex flex-wrap items-center gap-2">
              <h4 class="text-xs font-semibold uppercase tracking-wide text-gray-500">
                {{ t("recordPage.cost.localFact") }}
              </h4>
              <Badge variant="outline" :class="costStatusTone(view.local.fact.status)">
                {{ t(`recordPage.cost.status.${view.local.fact.status}`) }}
              </Badge>
              <Badge variant="outline" class="border-gray-200 bg-white text-gray-700">
                {{ view.local.fact.billing_mode }}
              </Badge>
            </div>
            <span class="font-mono text-xs text-gray-500">
              {{ timestamp(view.local.created_at) }}
            </span>
          </div>

          <div class="grid grid-cols-1 gap-2 sm:grid-cols-2 xl:grid-cols-4">
            <SummaryValue
              :label="t('recordPage.cost.fields.calculated')"
              :value="money(view.local.fact.calculated)"
            />
            <SummaryValue
              :label="t('recordPage.cost.fields.knownSubtotal')"
              :value="money(view.local.fact.known_subtotal)"
              :help="t('recordPage.cost.knownSubtotalHelp')"
            />
            <SummaryValue
              :label="t('recordPage.cost.fields.nonBillableReason')"
              :value="view.local.fact.non_billable_reason || unavailable"
            />
            <SummaryValue
              :label="t('recordPage.cost.fields.inputFingerprint')"
              :value="view.local.fact.input_fingerprint"
              mono
            />
          </div>

          <dl v-if="view.local.fact.context" class="grid grid-cols-1 gap-3 border-t border-gray-200 pt-4 text-xs sm:grid-cols-2 xl:grid-cols-4">
            <Field :label="t('recordPage.cost.fields.contextState')" :value="view.local.fact.context.state" />
            <Field :label="t('recordPage.cost.fields.providerId')" :value="integer(view.local.fact.context.provider_id)" mono />
            <Field :label="t('recordPage.cost.fields.modelId')" :value="integer(view.local.fact.context.model_id)" mono />
            <Field :label="t('recordPage.cost.fields.sourceId')" :value="integer(view.local.fact.context.upstream_source_id)" mono />
            <Field :label="t('recordPage.cost.fields.pricingAt')" :value="timestamp(view.local.fact.context.pricing_at)" mono />
            <Field :label="t('recordPage.cost.fields.rateCardId')" :value="integer(view.local.fact.context.binding?.rate_card_id)" mono />
            <Field :label="t('recordPage.cost.fields.versionId')" :value="integer(view.local.fact.context.version?.version_id)" mono />
            <Field :label="t('recordPage.cost.fields.pricingAdjustmentId')" :value="integer(view.local.fact.context.adjustment?.id)" mono />
            <Field :label="t('recordPage.cost.fields.selectedProfile')" :value="view.local.fact.context.selected_profile || unavailable" mono />
          </dl>
          <dl
            v-if="view.local.fact.selected_band && view.local.fact.adjustment_math"
            class="grid grid-cols-1 gap-3 border-t border-gray-200 pt-4 text-xs sm:grid-cols-2 xl:grid-cols-4"
          >
            <Field :label="t('recordPage.cost.fields.bandOrdinal')" :value="integer(view.local.fact.selected_band.band_ordinal)" mono />
            <Field :label="t('recordPage.cost.fields.bandMinimum')" :value="integer(view.local.fact.selected_band.band.min_total_input_tokens)" mono />
            <Field :label="t('recordPage.cost.fields.adjustmentFactor')" :value="integer(view.local.fact.adjustment_math.factor_ppm)" mono />
            <Field :label="t('recordPage.cost.fields.unadjustedSubtotal')" :value="formatPicoAmount(view.local.fact.adjustment_math.unadjusted_subtotal_picos, view.local.fact.context?.version?.currency) || unavailable" mono />
          </dl>
        </section>

        <section v-if="view.local.fact.lines.length" class="rounded-lg border border-gray-200 bg-white">
          <div class="border-b border-gray-100 px-3 py-3 sm:px-4">
            <h4 class="text-xs font-semibold uppercase tracking-wide text-gray-500">
              {{ t("recordPage.cost.lines", { count: view.local.fact.lines.length }) }}
            </h4>
          </div>
          <div class="divide-y divide-gray-100">
            <div v-for="line in view.local.fact.lines" :key="line.ordinal" class="grid grid-cols-2 gap-3 px-3 py-3 text-xs sm:grid-cols-4 sm:px-4">
              <Field :label="t('recordPage.cost.fields.meter')" :value="line.meter" mono />
              <Field :label="t('recordPage.cost.fields.usageQuantity')" :value="integer(line.usage_quantity)" mono />
              <Field :label="t('recordPage.cost.fields.priceReference')" :value="`${line.price_profile}/${line.band_ordinal}/${line.price_item_ordinal}`" mono />
              <Field :label="t('recordPage.cost.fields.unadjustedAmount')" :value="formatPicoAmount(line.unadjusted_amount_picos, line.currency) || unavailable" mono />
              <Field :label="t('recordPage.cost.fields.lineAmount')" :value="formatPicoAmount(line.amount_picos, line.currency) || unavailable" mono />
              <Field :label="t('recordPage.cost.fields.chargeTrigger')" :value="line.charge_trigger || unavailable" />
            </div>
          </div>
        </section>

        <section class="rounded-lg border border-gray-200 bg-white p-3 sm:p-4">
          <div class="flex flex-col gap-2 sm:flex-row sm:items-start sm:justify-between">
            <div>
              <h4 class="text-xs font-semibold uppercase tracking-wide text-gray-500">
                {{ t("recordPage.cost.settlement.title") }}
              </h4>
              <p class="mt-1 text-xs leading-5 text-gray-500">
                {{ t("recordPage.cost.settlement.description") }}
              </p>
            </div>
            <Badge v-if="view.settlement" variant="outline">
              {{ t(`recordPage.cost.settlement.status.${view.settlement.status}`) }}
            </Badge>
          </div>
          <p v-if="!view.settlement" class="mt-3 text-xs text-gray-500">
            {{ t("recordPage.cost.settlement.empty") }}
          </p>
          <dl v-else class="mt-3 grid grid-cols-1 gap-3 text-xs sm:grid-cols-2 xl:grid-cols-4">
            <Field
              :label="t('recordPage.cost.fields.settlementAccountAmount')"
              :value="settlementAccountAmount"
              mono
            />
            <Field
              :label="t('recordPage.cost.fields.settledAt')"
              :value="timestamp(view.settlement.created_at)"
              mono
            />
            <div class="min-w-0">
              <dt class="text-[11px] font-medium text-gray-500">{{ t("recordPage.cost.fields.creditAccount") }}</dt>
              <dd class="mt-1 break-words text-gray-900">
                <RouterLink
                  :to="{ name: 'ApiKey', query: { api_key_id: String(view.settlement.api_key_id) } }"
                  class="underline underline-offset-4 hover:text-gray-600"
                >
                  {{ t("recordPage.cost.settlement.openCredit", { id: view.settlement.credit_account_id }) }}
                </RouterLink>
              </dd>
            </div>
            <div class="min-w-0">
              <dt class="text-[11px] font-medium text-gray-500">{{ t("recordPage.cost.fields.fxFact") }}</dt>
              <dd class="mt-1 break-words text-gray-900">
                <RouterLink
                  :to="{ name: 'FxRate', query: { fact_id: String(view.settlement.fx_rate_fact_id) }, hash: `#fx-fact-${view.settlement.fx_rate_fact_id}` }"
                  class="underline underline-offset-4 hover:text-gray-600"
                >
                  #{{ view.settlement.fx_rate_fact_id }}
                </RouterLink>
              </dd>
            </div>
            <Field
              :label="t('recordPage.cost.fields.settlementFailure')"
              :value="view.settlement.failure_reason || unavailable"
              mono
            />
          </dl>
        </section>

        <section v-if="view.local.fact.issues.length" class="rounded-lg border border-amber-200 bg-amber-50/50 p-3 sm:p-4">
          <h4 class="text-xs font-semibold uppercase tracking-wide text-amber-900">
            {{ t("recordPage.cost.issues", { count: view.local.fact.issues.length }) }}
          </h4>
          <div class="mt-3 space-y-2">
            <div v-for="issue in view.local.fact.issues" :key="issue.ordinal" class="rounded-md border border-amber-200 bg-white px-3 py-2.5 text-xs">
              <div class="flex flex-wrap items-center gap-2">
                <span class="font-semibold text-gray-900">{{ issue.code }}</span>
                <span v-if="issue.meter" class="font-mono text-gray-500">{{ issue.meter }}</span>
                <span v-if="issue.price_profile" class="font-mono text-gray-500">
                  {{ issue.price_profile }}/{{ issue.band_ordinal }}/{{ issue.price_item_ordinal }}
                </span>
              </div>
              <p v-if="issue.safe_message" class="mt-1 leading-5 text-gray-600">{{ issue.safe_message }}</p>
            </div>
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
          <Badge variant="outline">{{ reportedState }}</Badge>
        </div>
        <dl v-if="view.reported" class="mt-3 grid grid-cols-1 gap-3 text-xs sm:grid-cols-2 xl:grid-cols-4">
          <Field :label="t('recordPage.cost.fields.profile')" :value="view.reported.profile" mono />
          <Field :label="t('recordPage.cost.fields.reportedAmount')" :value="reportedAmount" mono />
          <Field :label="t('recordPage.cost.fields.rawScalar')" :value="view.reported.raw_scalar || unavailable" mono />
          <Field :label="t('recordPage.cost.fields.jsonPath')" :value="view.reported.json_path || unavailable" mono />
          <Field :label="t('recordPage.cost.fields.errorCode')" :value="view.reported.error_code || unavailable" mono />
          <Field :label="t('recordPage.cost.fields.observedAt')" :value="timestamp(view.reported.observed_at)" mono />
        </dl>
        <details v-if="view.reported?.details" class="mt-3 rounded-lg border border-gray-200">
          <summary class="cursor-pointer px-3 py-2.5 text-xs font-semibold text-gray-800">
            {{ t("recordPage.cost.reported.details") }}
          </summary>
          <div class="border-t border-gray-100 p-3">
            <dl class="grid grid-cols-1 gap-3 text-xs sm:grid-cols-3">
              <Field :label="t('recordPage.cost.fields.originalSize')" :value="integer(view.reported.details.original_size_bytes)" mono />
              <Field :label="t('recordPage.cost.fields.truncated')" :value="booleanValue(view.reported.details.truncated)" />
              <Field :label="t('recordPage.cost.fields.sha256')" :value="view.reported.details.sha256" mono break-all />
            </dl>
            <pre class="mt-3 max-h-64 overflow-auto whitespace-pre-wrap break-all rounded-md bg-gray-950 p-3 text-[11px] leading-5 text-gray-100">{{ view.reported.details.json }}</pre>
          </div>
        </details>
        <div class="mt-3 border-t border-gray-100 pt-3">
          <h5 class="text-xs font-semibold text-gray-800">
            {{ t("recordPage.cost.comparison.title") }}
          </h5>
          <dl class="mt-3 grid grid-cols-1 gap-3 text-xs sm:grid-cols-2 xl:grid-cols-4">
            <Field :label="t('recordPage.cost.fields.comparisonState')" :value="comparisonState" />
            <Field :label="t('recordPage.cost.fields.difference')" :value="comparisonDifference" mono />
            <Field :label="t('recordPage.cost.fields.differenceRatio')" :value="view.comparison.difference_ratio || unavailable" mono />
            <Field :label="t('recordPage.cost.fields.comparisonReason')" :value="comparisonReason" />
          </dl>
        </div>
      </section>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, defineComponent, h } from "vue";
import { useI18n } from "vue-i18n";
import { CircleAlert, CircleSlash2, Loader2, RotateCcw } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { CostFactView, MoneyPicos, RequestEvidenceRuntime } from "@/services/types";
import {
  costStatusTone,
  evidenceRuntimeNeedsAttention,
  formatCostInteger,
  formatCostUtc,
  formatPicoAmount,
} from "../composables/costPresentation.ts";

const props = defineProps<{
  loading: boolean;
  error: string | null;
  view: CostFactView | null;
  runtimeLoading: boolean;
  runtimeError: string | null;
  runtime: RequestEvidenceRuntime | null;
}>();

defineEmits<{
  retry: [];
  "retry-runtime": [];
}>();

const { t } = useI18n();
const unavailable = computed(() => t("common.notAvailable"));
const runtimeAttention = computed(() =>
  props.runtime ? evidenceRuntimeNeedsAttention(props.runtime) : false,
);
const reportedState = computed(() =>
  props.view?.reported
    ? t(`recordPage.cost.reportedState.${props.view.reported.state}`)
    : t("recordPage.cost.reportedState.MISSING"),
);
const reportedAmount = computed(() =>
  props.view?.reported?.amount_picos == null
    ? unavailable.value
    : formatPicoAmount(
        props.view.reported.amount_picos,
        props.view.reported.currency_code,
      ) ?? unavailable.value,
);
const comparisonState = computed(() =>
  props.view
    ? t(`recordPage.cost.comparison.state.${props.view.comparison.state}`)
    : unavailable.value,
);
const comparisonReason = computed(() =>
  props.view?.comparison.reason
    ? t(`recordPage.cost.comparison.reason.${props.view.comparison.reason}`)
    : unavailable.value,
);
const comparisonDifference = computed(() => {
  const comparison = props.view?.comparison;
  if (!comparison || comparison.difference_picos == null) return unavailable.value;
  const currency =
    props.view?.reported?.currency_code ??
    props.view?.local?.fact.calculated?.currency ??
    props.view?.local?.fact.known_subtotal?.currency;
  return formatPicoAmount(comparison.difference_picos, currency) ?? unavailable.value;
});
const settlementAccountAmount = computed(() => {
  const value = props.view?.settlement;
  if (!value || value.converted_amount_picos == null) return unavailable.value;
  return formatPicoAmount(value.converted_amount_picos, value.account_currency) ?? unavailable.value;
});

const money = (value: MoneyPicos | null) =>
  value ? formatPicoAmount(value.amount_picos, value.currency) ?? unavailable.value : unavailable.value;
const integer = (value: number | null | undefined) =>
  formatCostInteger(value) ?? unavailable.value;
const timestamp = (value: number | null | undefined) =>
  formatCostUtc(value) ?? unavailable.value;
const booleanValue = (value: boolean) =>
  value ? t("common.yes") : t("common.no");

const SummaryValue = defineComponent({
  props: {
    label: { type: String, required: true },
    value: { type: String, required: true },
    help: { type: String, default: "" },
    mono: { type: Boolean, default: false },
  },
  setup(componentProps) {
    return () =>
      h("div", { class: "min-w-0 rounded-lg border border-gray-200 bg-white p-3" }, [
        h("p", { class: "text-[11px] font-medium text-gray-500" }, componentProps.label),
        h(
          "p",
          {
            class: [
              "mt-1 break-all text-sm font-semibold text-gray-900",
              componentProps.mono ? "font-mono text-xs" : "",
            ],
          },
          componentProps.value,
        ),
        componentProps.help
          ? h("p", { class: "mt-1 text-[11px] leading-4 text-gray-500" }, componentProps.help)
          : null,
      ]);
  },
});

const Field = defineComponent({
  props: {
    label: { type: String, required: true },
    value: { type: String, required: true },
    mono: { type: Boolean, default: false },
    breakAll: { type: Boolean, default: false },
  },
  setup(componentProps) {
    return () =>
      h("div", { class: "min-w-0" }, [
        h("dt", { class: "text-[11px] font-medium text-gray-500" }, componentProps.label),
        h(
          "dd",
          {
            class: [
              "mt-1 text-gray-900",
              componentProps.mono ? "font-mono" : "",
              componentProps.breakAll ? "break-all" : "break-words",
            ],
          },
          componentProps.value,
        ),
      ]);
  },
});
</script>
