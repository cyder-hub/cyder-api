<template>
  <section class="space-y-5" data-record-usage-cost>
    <div class="grid gap-3 sm:grid-cols-3" data-record-financial-summary>
      <article class="rounded-lg border border-border p-3" data-record-valuation>
        <h3 class="text-xs text-muted-foreground">{{ t("recordV2.valuationAmount") }}</h3>
        <p v-for="amount in money.valuation.amounts" :key="amount.currency" class="mt-1 font-mono text-sm font-semibold">{{ amount.amount }}</p>
        <p v-if="!money.valuation.amounts.length" class="mt-1 text-sm text-gray-500">{{ t("recordV2.noKnownValuation") }}</p>
        <p v-if="money.valuation.unknownComponents" class="mt-1 text-xs text-amber-700">{{ t("recordV2.partialAmount", { count: money.valuation.unknownComponents }) }}</p>
        <p v-if="money.valuationUsd.amount" class="mt-1 font-mono text-xs text-muted-foreground">{{ money.valuationUsd.amount }}</p>
        <p v-if="money.valuationUsd.unknownComponents" class="mt-1 text-xs text-amber-700">{{ t("recordV2.partialAmount", { count: money.valuationUsd.unknownComponents }) }}</p>
      </article>
      <article class="rounded-lg border border-border p-3" data-record-attributed-cost>
        <h3 class="text-xs text-muted-foreground">{{ t("recordV2.attributedCost") }}</h3>
        <p v-for="amount in money.cost.amounts" :key="amount.currency" class="mt-1 font-mono text-sm font-semibold">{{ amount.amount }}</p>
        <p v-if="!money.cost.amounts.length" class="mt-1 text-sm text-gray-500">{{ t(money.cost.applicableComponents ? "recordV2.noKnownValuation" : "recordV2.noAttributedCost") }}</p>
        <p v-if="money.cost.unknownComponents" class="mt-1 text-xs text-amber-700">{{ t("recordV2.partialAmount", { count: money.cost.unknownComponents }) }}</p>
        <p v-if="money.costUsd.amount" class="mt-1 font-mono text-xs text-muted-foreground">{{ money.costUsd.amount }}</p>
        <p v-if="money.costUsd.unknownComponents" class="mt-1 text-xs text-amber-700">{{ t("recordV2.partialAmount", { count: money.costUsd.unknownComponents }) }}</p>
        <p v-if="money.unclassifiedComponents" class="mt-1 text-xs text-amber-700">{{ t("recordV2.unclassifiedCost", { count: money.unclassifiedComponents }) }}</p>
      </article>
      <article class="rounded-lg border border-border p-3" data-record-wallet-debit>
        <h3 class="text-xs text-muted-foreground">{{ t("recordV2.walletDebit") }}</h3>
        <p v-if="money.walletDebit" class="mt-1 font-mono text-sm font-semibold">{{ money.walletDebit }}</p>
        <p v-else class="mt-1 text-sm text-gray-500">{{ t("recordV2.noPersistedDebit") }}</p>
        <p v-if="record.wallet_debit && !money.walletDebitBreakdownComplete" class="mt-1 text-xs text-amber-700">{{ t("recordV2.debitBreakdownUnavailable") }}</p>
        <p v-if="money.walletUsd.amount" class="mt-1 font-mono text-xs text-muted-foreground">{{ money.walletUsd.amount }}</p>
        <p v-if="money.walletUsd.unknownComponents" class="mt-1 text-xs text-amber-700">{{ t("recordV2.partialAmount", { count: money.walletUsd.unknownComponents }) }}</p>
      </article>
    </div>

    <div v-if="notable" class="flex flex-wrap gap-2">
      <Badge v-if="view.legacyUnvalued" variant="outline">{{
        t("recordV2.legacyUnvalued")
      }}</Badge>
      <Badge v-else-if="ratingStatus" variant="outline">{{
        label(ratingStatus)
      }}</Badge>
      <Badge v-if="record.cost.unknown_component_count" variant="destructive">
        {{
          t("recordV2.unknownComponents", {
            count: record.cost.unknown_component_count,
          })
        }}
      </Badge>
    </div>

    <div v-if="money.components.length" class="space-y-2" data-record-component-money>
      <h3 class="text-sm font-semibold">{{ t("recordV2.componentAmounts") }}</h3>
      <div v-for="component in money.components" :key="component.ordinal" class="grid gap-2 rounded-lg border border-border p-3 text-xs sm:grid-cols-4">
        <span class="font-medium">{{ componentRole(component.ordinal) }}</span>
        <span>{{ t("recordV2.valuationAmount") }}: <span class="font-mono">{{ component.valuation ?? t("common.notAvailable") }}</span></span>
        <span>{{ t("recordV2.attributedCost") }}: <span class="font-mono">{{ component.costAttribution === "INCLUDED" ? (component.valuation ?? t("common.notAvailable")) : t(`recordV2.costAttribution.${component.costAttribution}`) }}</span></span>
        <span>{{ t("recordV2.walletDebit") }}: <span class="font-mono">{{ component.walletDebit ?? t(component.walletDebitEnabled ? "recordV2.noPersistedDebit" : "recordV2.walletNotEnabled") }}</span></span>
      </div>
    </div>

    <div v-if="record.cost_components.length" class="space-y-2" data-record-price-lineage>
      <h3 class="text-sm font-semibold">{{ t("recordV2.savedPricing") }}</h3>
      <dl v-for="component in record.cost_components" :key="component.component_ordinal" class="grid gap-3 rounded-lg border border-border p-3 text-xs sm:grid-cols-3">
        <div><dt class="text-muted-foreground">{{ t("recordV2.rateCardIdentity") }}</dt><dd class="mt-1 break-all font-mono">{{ component.rate_card_id ?? t("common.notAvailable") }} / {{ component.rate_card_version_id ?? t("common.notAvailable") }}</dd></div>
        <div><dt class="text-muted-foreground">{{ t("recordV2.rateCardEffectiveFrom") }}</dt><dd class="mt-1">{{ component.rate_card_effective_from == null ? t("common.notAvailable") : formatDate(component.rate_card_effective_from) }}</dd></div>
        <div><dt class="text-muted-foreground">{{ t("recordV2.pricingInputs") }}</dt><dd class="mt-1 break-all font-mono">{{ component.rate_card_schema_version ?? t("common.notAvailable") }} / {{ component.price_profile ?? t("common.notAvailable") }} / {{ component.schedule?.version_id ?? t("common.notAvailable") }}</dd></div>
      </dl>
    </div>

    <div class="overflow-hidden rounded-lg border border-border">
      <Table>
        <TableHeader>
          <TableRow class="bg-muted/50 hover:bg-muted/50">
            <TableHead>{{ t("recordV2.usageItem") }}</TableHead>
            <TableHead>{{ t("recordV2.rateCardPrice") }}</TableHead>
            <TableHead class="text-right">{{
              t("recordV2.lineAmount")
            }}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          <TableRow v-for="row in view.rows" :key="row.key">
            <TableCell class="align-top">
              <p class="text-sm font-medium">
                {{ t(`recordV2.usageName.${row.labelKey}`) }}
              </p>
              <p class="mt-0.5 font-mono text-xs text-muted-foreground">
                {{
                  row.quantity == null
                    ? t("recordV2.unknownQuantity")
                    : number(row.quantity)
                }}
                <span v-if="row.componentOrdinal > 0" class="ml-1">
                  · {{ componentRole(row.componentOrdinal) }}
                </span>
              </p>
              <p v-if="row.unknownReason" class="mt-0.5 text-xs text-destructive">
                {{ label(row.unknownReason) }}
              </p>
            </TableCell>
            <TableCell class="align-top font-mono text-xs text-muted-foreground">
              {{ row.unitPrice ?? "/" }}
            </TableCell>
            <TableCell class="align-top text-right font-mono text-xs">
              {{ row.amount ?? "/" }}
            </TableCell>
          </TableRow>
        </TableBody>
      </Table>
      <p
        v-if="!view.rows.length"
        class="px-4 py-6 text-center text-sm text-muted-foreground"
      >
        {{ t("recordV2.noUsage") }}
      </p>
    </div>

    <p v-if="hasHostedTool" class="flex items-start gap-1.5 text-xs leading-5 text-gray-600">
      <Info class="mt-0.5 h-3.5 w-3.5 shrink-0" />
      <span>{{ t("recordV2.hostedToolIdentityHelp") }}</span>
    </p>

    <div v-if="record.image_results.length" data-record-image-results>
      <h3 class="text-sm font-semibold">{{ t("recordV2.imageResults") }}</h3>
      <div class="mt-3 grid gap-3 lg:grid-cols-2">
        <article
          v-for="image in record.image_results"
          :key="`${image.component_ordinal}:${image.result_ordinal}`"
          class="rounded-lg border border-border p-4"
        >
          <div class="flex items-start justify-between gap-3">
            <div class="min-w-0">
              <p class="truncate font-mono text-xs">{{ image.result_id }}</p>
              <p class="mt-1 text-xs text-muted-foreground">
                {{ label(image.result_class) }} · {{ label(image.source) }}
              </p>
            </div>
            <Badge variant="outline">{{ componentRole(image.component_ordinal) }}</Badge>
          </div>
          <dl class="mt-4 grid grid-cols-3 gap-3 text-xs">
            <div>
              <dt class="text-muted-foreground">{{ t("recordV2.produced") }}</dt>
              <dd class="mt-1 font-medium">{{ t("common.yes") }}</dd>
            </div>
            <div>
              <dt class="text-muted-foreground">
                {{ t("recordV2.materialized") }}
              </dt>
              <dd class="mt-1 font-medium">
                {{ image.projected ? t("common.yes") : t("common.no") }}
              </dd>
            </div>
            <div>
              <dt class="text-muted-foreground">{{ t("recordV2.delivery") }}</dt>
              <dd class="mt-1 font-medium">{{ deliveryLabel }}</dd>
            </div>
          </dl>
          <dl v-if="hasImageSpec(image)" class="mt-4 grid gap-2 text-xs sm:grid-cols-2">
            <div v-if="image.width != null && image.height != null">
              <dt class="text-muted-foreground">
                {{ t("recordV2.dimensions") }}
              </dt>
              <dd class="mt-1 font-mono">
                {{ image.width }}×{{ image.height }}
              </dd>
              <dd class="mt-0.5 text-gray-500">
                <template v-if="image.width_source === image.height_source">{{ specSource(image.width_source ?? "UNKNOWN") }}</template>
                <template v-else>
                  {{ t("recordV2.dimensionWidth") }}: {{ specSource(image.width_source ?? "UNKNOWN") }} ·
                  {{ t("recordV2.dimensionHeight") }}: {{ specSource(image.height_source ?? "UNKNOWN") }}
                </template>
              </dd>
            </div>
            <div v-if="image.resolution_namespace && image.resolution_value">
              <dt class="text-muted-foreground">
                {{ t("recordV2.resolution") }}
              </dt>
              <dd class="mt-1">
                {{ spec(image.resolution_namespace, image.resolution_value) }}
              </dd>
              <dd class="mt-0.5 text-gray-500">{{ specSource(image.resolution_source ?? "UNKNOWN") }}</dd>
            </div>
            <div v-if="image.quality_namespace && image.quality_value">
              <dt class="text-muted-foreground">{{ t("recordV2.quality") }}</dt>
              <dd class="mt-1">
                {{ spec(image.quality_namespace, image.quality_value) }}
              </dd>
              <dd class="mt-0.5 text-gray-500">{{ specSource(image.quality_source ?? "UNKNOWN") }}</dd>
            </div>
          </dl>
        </article>
      </div>
    </div>

    <div
      v-if="record.credit_settlement"
      data-record-settlement
      class="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs"
    >
      <span class="text-muted-foreground">{{ t("recordV2.settlement") }}</span>
      <span>{{ label(record.credit_settlement.status) }}</span>
      <span v-if="record.credit_settlement.credit_account_id" class="font-mono">
        #{{ record.credit_settlement.credit_account_id }}
      </span>
      <span v-if="record.credit_settlement.failure_reason" class="text-destructive">
        {{ label(record.credit_settlement.failure_reason) }}
      </span>
      <span v-if="record.credit_settlement.unknown_exposure_added" class="text-amber-700">
        {{ t("recordV2.unknownExposure") }}
      </span>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { Info } from "lucide-vue-next";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import type { RequestImageResult, RequestRecordDetail } from "@/services/types";
import { formatNumberValue } from "@/utils/number";
import { formatDate } from "../composables/recordFormat";
import { requestFinancialPresentation } from "../composables/costPresentation";
import { buildRecordUsageCostView } from "../composables/recordUsageCost";

const props = defineProps<{ record: RequestRecordDetail }>();
const { t, te } = useI18n();
const number = (value: number | string) => formatNumberValue(typeof value === "string" ? BigInt(value) : value);
const label = (value: string | null) => {
  if (!value) return t("common.notAvailable");
  const key = `recordPage.diagnostics.enum.${value}`;
  return te(key) ? t(key) : value;
};
const view = computed(() =>
  buildRecordUsageCostView(props.record, t, number),
);
const money = computed(() => requestFinancialPresentation(props.record));
const ratingStatus = computed(() =>
  props.record.cost.rating_status === "RATED" ||
  props.record.cost.rating_status === "FREE"
    ? null
    : props.record.cost.rating_status,
);
const notable = computed(
  () =>
    view.value.legacyUnvalued ||
    ratingStatus.value !== null ||
    props.record.cost.unknown_component_count > 0,
);
const deliveryLabel = computed(
  () => `${label(props.record.terminal_stage)} · ${label(props.record.visibility)}`,
);
const hasHostedTool = computed(() =>
  props.record.cost_components.some((component) => component.component_role === "HOSTED_IMAGE_TOOL"),
);
const componentRole = (ordinal: number) => {
  const role = props.record.cost_components.find((component) => component.component_ordinal === ordinal)?.component_role;
  return role ? label(role) : t("recordV2.component", { ordinal });
};
const hasImageSpec = (image: RequestImageResult) =>
  (image.width != null && image.height != null) ||
  Boolean(image.resolution_namespace && image.resolution_value) ||
  Boolean(image.quality_namespace && image.quality_value);
const specSource = (source: string) => {
  const key = `recordV2.specSource.${source}`;
  return te(key) ? t(key) : t("recordV2.specSource.UNKNOWN");
};
const specNamespace = (namespace: string) => {
  const labels: Record<string, string> = {
    "openai.images": "OPENAI",
    "gemini.images": "GEMINI",
    "siliconflow.images": "SILICONFLOW",
    openrouter: "OPENROUTER",
    "xai.images": "XAI",
    "newapi.images": "NEW_API",
  };
  const key = labels[namespace];
  return key ? t(`providerEditPage.channel.types.${key}`) : t("recordV2.imageSpec");
};
const spec = (namespace: string | null, value: string | null) =>
  namespace && value ? `${specNamespace(namespace)} · ${value}` : t("common.notAvailable");
</script>
