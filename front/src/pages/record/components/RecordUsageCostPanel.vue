<template>
  <section class="space-y-5" data-record-usage-cost>
    <div
      v-if="view.total"
      class="flex flex-wrap items-baseline justify-between gap-2"
      data-record-total-cost
    >
      <span class="text-xs text-muted-foreground">{{
        t("recordV2.costTotal")
      }}</span>
      <span class="font-mono text-lg font-semibold">{{ view.total }}</span>
    </div>

    <div v-if="notable" class="flex flex-wrap gap-2">
      <Badge v-if="view.free" variant="outline">{{
        t("recordV2.freeRequest")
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
      <span
        v-if="
          record.credit_settlement.converted_amount_picos != null &&
          record.credit_settlement.account_currency_code
        "
        class="font-mono"
      >
        {{
          formatPicoAmount(
            record.credit_settlement.converted_amount_picos,
            record.credit_settlement.account_currency_code,
          )
        }}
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
import { formatPicoAmount } from "../composables/costPresentation";
import { buildRecordUsageCostView } from "../composables/recordUsageCost";

const props = defineProps<{ record: RequestRecordDetail }>();
const { t, te } = useI18n();
const number = (value: number) => formatNumberValue(value);
const label = (value: string | null) => {
  if (!value) return t("common.notAvailable");
  const key = `recordPage.diagnostics.enum.${value}`;
  return te(key) ? t(key) : value;
};
const view = computed(() =>
  buildRecordUsageCostView(props.record, t, formatNumberValue),
);
const ratingStatus = computed(() =>
  props.record.cost.rating_status === "RATED" ||
  props.record.cost.rating_status === "FREE"
    ? null
    : props.record.cost.rating_status,
);
const notable = computed(
  () =>
    view.value.free ||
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
