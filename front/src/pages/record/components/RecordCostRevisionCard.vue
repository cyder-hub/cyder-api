<template>
  <details
    class="group overflow-hidden rounded-lg border border-gray-200 bg-white"
    :open="latest"
  >
    <summary class="flex cursor-pointer list-none flex-col gap-2 px-3 py-3 marker:hidden sm:flex-row sm:items-center sm:justify-between sm:px-4">
      <div class="flex min-w-0 flex-wrap items-center gap-2">
        <ChevronRight class="h-4 w-4 shrink-0 text-gray-400 transition-transform group-open:rotate-90" />
        <span class="font-mono text-sm font-semibold text-gray-900">
          {{ t("recordPage.cost.revision", { revision: revision.revision }) }}
        </span>
        <Badge v-if="latest" class="border-gray-900 bg-gray-900 text-white hover:bg-gray-900">
          {{ t("recordPage.cost.latest") }}
        </Badge>
        <Badge variant="outline" :class="costStatusTone(revision.fact.status)">
          {{ enumLabel("status", revision.fact.status) }}
        </Badge>
        <Badge variant="secondary">
          {{ enumLabel("trigger", revision.fact.trigger) }}
        </Badge>
      </div>
      <span class="font-mono text-xs text-gray-500">
        {{ timestamp(revision.created_at) }}
      </span>
    </summary>

    <div class="space-y-5 border-t border-gray-100 px-3 py-4 sm:px-4">
      <div class="grid grid-cols-1 gap-2 sm:grid-cols-2 xl:grid-cols-4">
        <ValueCard
          :label="t('recordPage.cost.fields.calculated')"
          :value="money(revision.fact.calculated)"
        />
        <ValueCard
          :label="t('recordPage.cost.fields.knownSubtotal')"
          :value="money(revision.fact.known_subtotal)"
          :help="t('recordPage.cost.knownSubtotalHelp')"
        />
        <ValueCard
          :label="t('recordPage.cost.fields.lineCount')"
          :value="String(revision.fact.lines.length)"
        />
        <ValueCard
          :label="t('recordPage.cost.fields.issueCount')"
          :value="String(revision.fact.issues.length)"
        />
      </div>

      <dl class="grid grid-cols-1 gap-x-5 gap-y-3 text-xs sm:grid-cols-2 xl:grid-cols-3">
        <Field :label="t('recordPage.cost.fields.reason')" :value="revision.fact.reason || t('recordPage.cost.values.initialReason')" />
        <Field :label="t('recordPage.cost.fields.schemaVersion')" :value="String(revision.fact.schema_version)" mono />
        <Field :label="t('recordPage.cost.fields.engineVersion')" :value="String(revision.fact.engine_version)" mono />
        <Field :label="t('recordPage.cost.fields.fingerprint')" :value="revision.fact.input_fingerprint" mono break-all />
      </dl>

      <section class="space-y-3">
        <h4 class="text-xs font-semibold uppercase tracking-wide text-gray-500">
          {{ t("recordPage.cost.sections.context") }}
        </h4>
        <div
          v-if="!revision.fact.context"
          class="rounded-lg border border-gray-200 bg-gray-50 px-3 py-3 text-xs leading-5 text-gray-500"
        >
          {{ t("recordPage.cost.contextMissing") }}
        </div>
        <template v-else>
          <dl class="grid grid-cols-1 gap-x-5 gap-y-3 rounded-lg border border-gray-200 bg-gray-50/50 p-3 text-xs sm:grid-cols-2 xl:grid-cols-4">
            <Field :label="t('recordPage.cost.fields.contextState')" :value="enumLabel('contextState', revision.fact.context.state)" />
            <Field :label="t('recordPage.cost.fields.pricingAt')" :value="timestamp(revision.fact.context.pricing_at)" mono />
            <Field :label="t('recordPage.cost.fields.providerId')" :value="`#${revision.fact.context.provider_id}`" mono />
            <Field :label="t('recordPage.cost.fields.modelId')" :value="`#${revision.fact.context.model_id}`" mono />
            <Field :label="t('recordPage.cost.fields.sourceId')" :value="`#${revision.fact.context.upstream_source_id}`" mono />
          </dl>

          <div class="grid grid-cols-1 gap-3 xl:grid-cols-2">
            <div class="rounded-lg border border-gray-200 p-3">
              <h5 class="text-xs font-semibold text-gray-800">
                {{ t("recordPage.cost.sections.bindingSnapshot") }}
              </h5>
              <p v-if="!revision.fact.context.binding" class="mt-2 text-xs text-gray-500">
                {{ t("recordPage.cost.values.none") }}
              </p>
              <template v-else>
                <dl class="mt-3 grid grid-cols-2 gap-3 text-xs">
                  <Field :label="t('recordPage.cost.fields.rateCardId')" :value="`#${revision.fact.context.binding.rate_card_id}`" mono />
                  <Field :label="t('recordPage.cost.fields.bindingRevision')" :value="String(revision.fact.context.binding.revision)" mono />
                  <Field :label="t('recordPage.cost.fields.modelId')" :value="`#${revision.fact.context.binding.model_id}`" mono />
                </dl>
                <RouterLink
                  :to="{ name: 'RateCardEdit', params: { id: revision.fact.context.binding.rate_card_id } }"
                  class="mt-3 inline-flex text-xs font-medium text-gray-700 underline underline-offset-4 hover:text-gray-950 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-gray-300"
                >
                  {{ t("recordPage.cost.actions.openRateCard") }}
                </RouterLink>
                <p class="mt-1 text-[11px] leading-4 text-gray-500">
                  {{ t("recordPage.cost.snapshotLinkHelp") }}
                </p>
              </template>
            </div>

            <div class="rounded-lg border border-gray-200 p-3">
              <h5 class="text-xs font-semibold text-gray-800">
                {{ t("recordPage.cost.sections.versionSnapshot") }}
              </h5>
              <p v-if="!revision.fact.context.version" class="mt-2 text-xs text-gray-500">
                {{ t("recordPage.cost.values.none") }}
              </p>
              <dl v-else class="mt-3 grid grid-cols-2 gap-3 text-xs">
                <Field :label="t('recordPage.cost.fields.rateCardId')" :value="`#${revision.fact.context.version.rate_card_id}`" mono />
                <Field :label="t('recordPage.cost.fields.versionId')" :value="`#${revision.fact.context.version.version_id}`" mono />
                <Field :label="t('recordPage.cost.fields.versionNumber')" :value="String(revision.fact.context.version.version_number)" mono />
                <Field :label="t('recordPage.cost.fields.versionRevision')" :value="String(revision.fact.context.version.revision)" mono />
                <Field :label="t('recordPage.cost.fields.modelKind')" :value="revision.fact.context.version.model_kind" mono />
                <Field :label="t('recordPage.cost.fields.currency')" :value="revision.fact.context.version.currency" mono />
                <Field :label="t('recordPage.cost.fields.effectiveFrom')" :value="timestamp(revision.fact.context.version.effective_from)" mono />
              </dl>
            </div>
          </div>

          <div class="rounded-lg border border-gray-200 p-3">
            <h5 class="text-xs font-semibold text-gray-800">
              {{ t("recordPage.cost.sections.promotionSnapshot") }}
            </h5>
            <p v-if="!revision.fact.context.promotion" class="mt-2 text-xs text-gray-500">
              {{ t("recordPage.cost.values.none") }}
            </p>
            <dl v-else class="mt-3 grid grid-cols-1 gap-3 text-xs sm:grid-cols-2 xl:grid-cols-4">
              <Field :label="t('recordPage.cost.fields.promotionId')" :value="`#${revision.fact.context.promotion.id}`" mono />
              <Field :label="t('recordPage.cost.fields.promotionRevision')" :value="String(revision.fact.context.promotion.revision)" mono />
              <Field :label="t('recordPage.cost.fields.promotionTarget')" :value="promotionTarget(revision.fact.context.promotion)" mono />
              <Field :label="t('recordPage.cost.fields.promotionMultiplier')" :value="`×${revision.fact.context.promotion.multiplier}`" mono />
              <Field :label="t('recordPage.cost.fields.startsAt')" :value="timestamp(revision.fact.context.promotion.starts_at)" mono />
              <Field :label="t('recordPage.cost.fields.endsAt')" :value="timestamp(revision.fact.context.promotion.ends_at)" mono />
              <Field :label="t('recordPage.cost.fields.cancelledAt')" :value="timestamp(revision.fact.context.promotion.cancelled_at)" mono />
              <Field :label="t('recordPage.cost.fields.terminatedAt')" :value="timestamp(revision.fact.context.promotion.terminated_at)" mono />
            </dl>
          </div>

          <details v-if="revision.fact.context.version" class="rounded-lg border border-gray-200">
            <summary class="cursor-pointer px-3 py-3 text-xs font-semibold text-gray-800">
              {{ t("recordPage.cost.sections.pricingSnapshot") }}
            </summary>
            <div class="space-y-3 border-t border-gray-100 p-3">
              <PriceBand
                :title="t('recordPage.cost.baseBand')"
                :band="revision.fact.context.version.config.base"
                :currency="revision.fact.context.version.currency"
              />
              <PriceBand
                v-for="(band, index) in revision.fact.context.version.config.tiers"
                :key="`${band.min_total_input_tokens}:${index}`"
                :title="t('recordPage.cost.tierBand', { threshold: integer(band.min_total_input_tokens) })"
                :band="band"
                :currency="revision.fact.context.version.currency"
              />
              <div v-if="revision.fact.context.version.config.tou_windows.length" class="space-y-2">
                <h6 class="text-xs font-semibold text-gray-700">
                  {{ t("recordPage.cost.sections.touWindows") }}
                </h6>
                <div
                  v-for="(window, index) in revision.fact.context.version.config.tou_windows"
                  :key="`${window.weekday}:${window.start_minute}:${window.end_minute}:${index}`"
                  class="grid grid-cols-2 gap-2 rounded-md bg-gray-50 px-3 py-2 text-xs sm:grid-cols-4"
                >
                  <Field :label="t('recordPage.cost.fields.weekday')" :value="String(window.weekday)" mono />
                  <Field :label="t('recordPage.cost.fields.startMinute')" :value="String(window.start_minute)" mono />
                  <Field :label="t('recordPage.cost.fields.endMinute')" :value="String(window.end_minute)" mono />
                  <Field :label="t('recordPage.cost.fields.multiplier')" :value="multiplier(window.multiplier_ppm)" mono />
                </div>
              </div>
            </div>
          </details>
        </template>
      </section>

      <details class="rounded-lg border border-gray-200">
        <summary class="cursor-pointer px-3 py-3 text-xs font-semibold text-gray-800">
          {{ t("recordPage.cost.sections.lines", { count: revision.fact.lines.length }) }}
        </summary>
        <div class="space-y-2 border-t border-gray-100 p-3">
          <p v-if="revision.fact.lines.length === 0" class="text-xs text-gray-500">
            {{ t("recordPage.cost.values.noLines") }}
          </p>
          <article
            v-for="line in revision.fact.lines"
            :key="line.ordinal"
            class="rounded-lg border border-gray-200 bg-gray-50/40 p-3"
          >
            <div class="flex flex-col gap-1 sm:flex-row sm:items-center sm:justify-between">
              <h5 class="font-mono text-xs font-semibold text-gray-900">
                #{{ line.ordinal }} · {{ meterLabel(line.meter) }}
              </h5>
              <span class="font-mono text-xs font-semibold text-gray-900">
                {{ pico(line.amount_picos, line.currency) }}
              </span>
            </div>
            <dl class="mt-3 grid grid-cols-2 gap-3 text-xs xl:grid-cols-4">
              <Field :label="t('recordPage.cost.fields.usageQuantity')" :value="integer(line.usage_quantity)" mono />
              <Field :label="t('recordPage.cost.fields.usageSource')" :value="line.usage_source ? enumLabel('usageSource', line.usage_source) : unavailable" />
              <Field :label="t('recordPage.cost.fields.band')" :value="line.band_is_tier ? t('recordPage.cost.values.tier', { threshold: integer(line.band_min_total_input_tokens) }) : t('recordPage.cost.values.base')" />
              <Field :label="t('recordPage.cost.fields.quotedAmount')" :value="pico(line.quoted_amount_picos, line.currency)" mono />
              <Field :label="t('recordPage.cost.fields.pricingQuantity')" :value="integer(line.pricing_quantity)" mono />
              <Field :label="t('recordPage.cost.fields.chargeTrigger')" :value="line.charge_trigger ? enumLabel('chargeTrigger', line.charge_trigger) : unavailable" />
              <Field :label="t('recordPage.cost.fields.triggerMatched')" :value="booleanValue(line.trigger_matched)" />
              <Field :label="t('recordPage.cost.fields.touWindow')" :value="touWindow(line)" mono />
              <Field :label="t('recordPage.cost.fields.touMultiplier')" :value="multiplier(line.tou_multiplier_ppm)" mono />
              <Field :label="t('recordPage.cost.fields.promotionMultiplier')" :value="multiplier(line.promotion_multiplier_ppm)" mono />
            </dl>
          </article>
        </div>
      </details>

      <details class="rounded-lg border border-gray-200" :open="revision.fact.issues.length > 0">
        <summary class="cursor-pointer px-3 py-3 text-xs font-semibold text-gray-800">
          {{ t("recordPage.cost.sections.issues", { count: revision.fact.issues.length }) }}
        </summary>
        <div class="space-y-2 border-t border-gray-100 p-3">
          <p v-if="revision.fact.issues.length === 0" class="text-xs text-gray-500">
            {{ t("recordPage.cost.values.noIssues") }}
          </p>
          <article
            v-for="issue in revision.fact.issues"
            :key="issue.ordinal"
            class="rounded-lg border border-amber-200 bg-amber-50/60 p-3"
          >
            <div class="flex flex-wrap items-center gap-2">
              <Badge variant="outline" class="border-amber-300 bg-white text-amber-800">
                {{ issueLabel(issue.code) }}
              </Badge>
              <span class="font-mono text-[11px] text-amber-800">#{{ issue.ordinal }}</span>
            </div>
            <p v-if="issue.safe_message" class="mt-2 text-xs leading-5 text-amber-950">
              {{ issue.safe_message }}
            </p>
            <dl class="mt-2 grid grid-cols-2 gap-3 text-xs">
              <Field :label="t('recordPage.cost.fields.meter')" :value="issue.meter ? meterLabel(issue.meter) : unavailable" />
              <Field :label="t('recordPage.cost.fields.ruleId')" :value="issue.rule_id == null ? unavailable : `#${issue.rule_id}`" mono />
            </dl>
          </article>
        </div>
      </details>
    </div>
  </details>
</template>

<script setup lang="ts">
import { defineComponent, h, type PropType } from "vue";
import { useI18n } from "vue-i18n";
import { ChevronRight } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import type {
  CostFactLine,
  CostFactRevision,
  FrozenPriceBand,
  MoneyPicos,
  PromotionSnapshot,
  UsageMeter,
} from "@/services/types";
import {
  costStatusTone,
  formatCostInteger,
  formatCostUtc,
  formatPicoAmount,
  formatPpmMultiplier,
} from "../composables/costPresentation";

defineProps<{
  revision: CostFactRevision;
  latest?: boolean;
}>();

const { t } = useI18n();
const unavailable = t("recordPage.cost.values.unavailable");
const unsafe = t("recordPage.cost.values.unsafeInteger");

const pico = (amount: number | null | undefined, currency?: string | null) =>
  formatPicoAmount(amount, currency) ?? (amount == null ? unavailable : unsafe);
const money = (value: MoneyPicos | null) =>
  value ? pico(value.amount_picos, value.currency) : unavailable;
const integer = (value: number | null | undefined) =>
  formatCostInteger(value) ?? (value == null ? unavailable : unsafe);
const multiplier = (value: number) => formatPpmMultiplier(value) ?? unsafe;
const timestamp = (value: number | null | undefined) =>
  formatCostUtc(value) ?? (value == null ? unavailable : unsafe);
const enumLabel = (group: string, value: string) =>
  t(`recordPage.cost.${group}.${value}`);
const meterLabel = (meter: UsageMeter) => t(`recordPage.cost.meters.${meter}`);
const issueLabel = (code: string) => t(`recordPage.cost.issueCodes.${code}`);
const booleanValue = (value: boolean | null) =>
  value == null
    ? unavailable
    : t(`recordPage.cost.values.${value ? "yes" : "no"}`);
const promotionTarget = (promotion: PromotionSnapshot) =>
  promotion.target.scope === "PROVIDER"
    ? t("recordPage.cost.values.target", {
        scope: t("recordPage.cost.scope.PROVIDER"),
        id: integer(promotion.target.provider_id),
      })
    : t("recordPage.cost.values.target", {
        scope: t("recordPage.cost.scope.MODEL"),
        id: integer(promotion.target.model_id),
      });
const touWindow = (line: CostFactLine) =>
  line.tou_weekday == null
    ? t("recordPage.cost.values.none")
    : `${line.tou_weekday} · ${line.tou_start_minute}–${line.tou_end_minute}`;

const Field = defineComponent({
  props: {
    label: { type: String, required: true },
    value: { type: [String, Number], required: true },
    mono: Boolean,
    breakAll: Boolean,
  },
  setup(props) {
    return () =>
      h("div", { class: "min-w-0" }, [
        h("dt", { class: "text-[11px] text-gray-500" }, props.label),
        h(
          "dd",
          {
            class: [
              "mt-0.5 text-xs font-medium text-gray-900",
              props.mono ? "font-mono" : "",
              props.breakAll ? "break-all" : "break-words",
            ],
          },
          String(props.value),
        ),
      ]);
  },
});

const ValueCard = defineComponent({
  props: {
    label: { type: String, required: true },
    value: { type: String, required: true },
    help: { type: String, default: "" },
  },
  setup(props) {
    return () =>
      h("div", { class: "rounded-lg border border-gray-200 bg-gray-50 px-3 py-3" }, [
        h("dt", { class: "text-[11px] font-medium text-gray-500" }, props.label),
        h("dd", { class: "mt-1 break-all font-mono text-sm font-semibold text-gray-900" }, props.value),
        props.help
          ? h("p", { class: "mt-1 text-[10px] leading-4 text-gray-500" }, props.help)
          : null,
      ]);
  },
});

const PriceBand = defineComponent({
  props: {
    title: { type: String, required: true },
    band: { type: Object as PropType<FrozenPriceBand>, required: true },
    currency: { type: String, required: true },
  },
  setup(props) {
    return () =>
      h("div", { class: "rounded-lg bg-gray-50 p-3" }, [
        h("h6", { class: "text-xs font-semibold text-gray-700" }, props.title),
        h(
          "div",
          { class: "mt-2 space-y-2" },
          props.band.items.map((item) =>
            h("div", { class: "grid grid-cols-1 gap-1 text-xs sm:grid-cols-3" }, [
              h("span", { class: "text-gray-700" }, meterLabel(item.meter)),
              h("span", { class: "font-mono text-gray-900" }, pico(item.amount_picos, props.currency)),
              h(
                "span",
                { class: "font-mono text-gray-500 sm:text-right" },
                `${t("recordPage.cost.perQuantity", { quantity: integer(item.pricing_quantity) })}${item.charge_trigger ? ` · ${enumLabel("chargeTrigger", item.charge_trigger)}` : ""}`,
              ),
            ]),
          ),
        ),
      ]);
  },
});
</script>
