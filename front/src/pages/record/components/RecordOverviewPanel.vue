<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { CircleAlert, Loader2 } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import HelpHint from "@/components/HelpHint.vue";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import type { CostFactLine, CostFactView, RequestRecordDetail, UsageMeter } from "@/services/types";
import { usageMeterLabel } from "@/utils/usageMeter";
import { formatDate, formatMilliseconds, getStatusBadgeVariant } from "../composables/recordFormat";
import { formatPicoAmount } from "../composables/costPresentation";
import { presentRequestIdentity } from "../composables/requestIdentityPresentation";
import { buildRecordTokenSummary, calculateRecordTps } from "../composables/recordUsagePresentation";
import RecordMoneySummary from "./RecordMoneySummary.vue";

const props = defineProps<{
  loading: boolean;
  error: string | null;
  record: RequestRecordDetail | null;
  costLoading: boolean;
  costError: string | null;
  costView: CostFactView | null;
}>();
defineEmits<{ retry: []; retryCost: []; openDiagnostics: [] }>();
const { t, te } = useI18n();

const integer = (value: number | null | undefined) =>
  value == null || !Number.isSafeInteger(value) ? null : new Intl.NumberFormat().format(value);
const meterLabel = (meter: UsageMeter) => usageMeterLabel(meter, t);
const statusLabel = computed(() => {
  const status = props.record?.outcome.status;
  if (!status) return "";
  const key = `recordPage.diagnostics.enum.${status}`;
  return te(key) ? t(key) : status;
});
const usage = computed(() => props.record?.usage_fact ?? null);
const tokenSummary = computed(() => buildRecordTokenSummary(props.record));
const inputTokens = computed(() => tokenSummary.value.input);
const outputTokens = computed(() => tokenSummary.value.output);
const tps = computed(() => {
  const timing = props.record?.timing;
  return timing ? calculateRecordTps(outputTokens.value, timing.first_token_after_ms, timing.total_duration_ms) : null;
});
const tokenQuantity = (value: number | null) =>
  value == null || !Number.isSafeInteger(value) ? t("recordPage.usage.states.UNAVAILABLE") : integer(value) ?? t("recordPage.usage.states.UNAVAILABLE");
const tokenFlow = computed(() => `${tokenQuantity(inputTokens.value)} → ${tokenQuantity(outputTokens.value)}`);
const cacheRate = computed(() => tokenSummary.value.cacheRate == null
  ? t("recordPage.usage.states.UNAVAILABLE")
  : `${(tokenSummary.value.cacheRate * 100).toFixed(1)}%`);
const tokenDetailRows = computed(() => [
  { label: t("recordPage.usage.summary.totalInput"), value: tokenQuantity(tokenSummary.value.input) },
  { label: t("recordPage.table.output"), value: tokenQuantity(tokenSummary.value.output) },
  { label: t("recordPage.usage.fields.token.cache_write"), value: tokenQuantity(tokenSummary.value.cacheWrite) },
  { label: t("recordPage.usage.fields.token.cache_read"), value: tokenQuantity(tokenSummary.value.cacheRead) },
  { label: t("recordPage.usage.fields.reasoning_output_tokens"), value: tokenQuantity(tokenSummary.value.reasoning) },
  { label: t("recordPage.usage.fields.image_input_tokens"), value: tokenQuantity(tokenSummary.value.imageInput) },
  { label: t("recordPage.usage.fields.image_output_tokens"), value: tokenQuantity(tokenSummary.value.imageOutput) },
  { label: t("recordPage.usage.summary.observedTotal"), value: tokenQuantity(tokenSummary.value.total) },
  { label: t("recordPage.table.cacheRate"), value: cacheRate.value },
]);
const requestIdentity = computed(() =>
  props.record ? presentRequestIdentity(props.record.requested_model, props.record.logical_model) : null,
);
const costAmount = computed(() => {
  const view = props.costView;
  if (!view) return null;
  if (view.settlement?.converted_amount_picos != null) {
    return { text: formatPicoAmount(view.settlement.converted_amount_picos, view.settlement.account_currency), estimated: false };
  }
  const money = view.local?.fact.calculated ?? view.local?.fact.known_subtotal ?? null;
  if (view.local?.fact.status === "NOT_BILLABLE") return { text: t("recordPage.table.free"), estimated: false };
  return money ? { text: formatPicoAmount(money.amount_picos, money.currency), estimated: true } : null;
});
const metrics = computed(() => {
  const record = props.record;
  if (!record) return [];
  return [
    record.timing.first_token_after_ms != null ? { label: t("recordPage.table.ttft"), value: formatMilliseconds(record.timing.first_token_after_ms) } : null,
    tps.value != null ? { label: "TPS", value: tps.value.toFixed(1) } : null,
    costAmount.value?.text ? { label: t("recordPage.table.cost"), value: `${costAmount.value.text}${costAmount.value.estimated ? ` · ${t("recordPage.table.estimated")}` : ""}` } : null,
    { label: t("recordPage.table.cacheRate"), value: cacheRate.value },
    { label: t("recordPage.detail.fields.receivedAt"), value: formatDate(record.timing.received_at) },
    { label: t("recordPage.detail.fields.totalDuration"), value: formatMilliseconds(record.timing.total_duration_ms) },
  ].filter((item): item is { label: string; value: string } => Boolean(item?.value));
});

const usageQuantities = computed<Record<UsageMeter, number | null>>(() => ({
  "token.uncached_input": usage.value?.meters.token_uncached_input?.quantity ?? null,
  "token.cache_write": usage.value?.meters.token_cache_write?.quantity ?? null,
  "token.cache_read": usage.value?.meters.token_cache_read?.quantity ?? null,
  "token.output": usage.value?.meters.token_output?.quantity ?? null,
  "request.count": usage.value?.meters.request_count.quantity ?? null,
  "image.input_count": usage.value?.meters.image_input_count?.quantity ?? null,
  "image.output_count": usage.value?.meters.image_output_count?.quantity ?? null,
}));
const costLines = computed(() => new Map((props.costView?.local?.fact.lines ?? []).map((line) => [line.meter, line])));
const billingRows = computed(() =>
  (Object.entries(usageQuantities.value) as Array<[UsageMeter, number | null]>)
    .filter(([, quantity]) => quantity != null)
    .map(([meter, quantity]) => ({ meter, quantity: quantity!, line: costLines.value.get(meter) ?? null })),
);
const unitPrice = (line: CostFactLine) =>
  `${formatPicoAmount(line.quoted_amount_picos, line.currency) ?? ""} / ${new Intl.NumberFormat().format(line.pricing_quantity)}`;
const adjustment = (line: CostFactLine) => `${(line.adjustment_factor_ppm / 1_000_000).toFixed(4)}×`;
</script>

<template>
  <div v-if="loading" class="flex min-h-72 items-center justify-center px-4 py-16">
    <Loader2 class="mr-2 size-5 animate-spin text-muted-foreground" />
    <span class="text-sm text-muted-foreground">{{ t("recordPage.detail.loading") }}</span>
  </div>
  <div v-else-if="error" class="flex min-h-72 flex-col items-center justify-center px-6 py-16 text-center">
    <CircleAlert class="size-7 text-destructive" />
    <p class="mt-3 text-sm font-semibold">{{ t("recordPage.detail.errorTitle") }}</p>
    <p class="mt-1 max-w-lg text-xs text-muted-foreground">{{ error }}</p>
    <Button class="mt-4" variant="outline" @click="$emit('retry')">{{ t("common.retry") }}</Button>
  </div>
  <div v-else-if="record" class="divide-y divide-border">
    <section class="px-4 py-4 sm:px-6">
      <div class="flex items-center justify-between gap-3">
        <Badge :variant="getStatusBadgeVariant(record.outcome.status)">{{ statusLabel }}</Badge>
        <span v-if="record.outcome.error_summary" class="truncate text-xs text-destructive">{{ record.outcome.error_summary }}</span>
      </div>
      <div class="mt-4 flex items-end gap-2">
        <div class="min-w-0">
          <dt class="text-xs text-muted-foreground">{{ t("recordPage.detail.fields.tokenFlow") }}</dt>
          <dd class="mt-1 font-mono text-xl font-semibold tabular-nums">{{ tokenFlow }}</dd>
        </div>
        <HelpHint :label="t('recordPage.detail.fields.tokenDetails')" side="bottom" align="start" content-class="w-80">
          <div class="space-y-2">
            <p class="text-xs font-semibold text-foreground">{{ t("recordPage.detail.fields.tokenDetails") }}</p>
            <dl class="space-y-1.5 text-xs">
              <div v-for="row in tokenDetailRows" :key="row.label" class="flex items-start justify-between gap-4">
                <dt class="text-muted-foreground">{{ row.label }}</dt>
                <dd class="font-mono font-medium text-foreground">{{ row.value }}</dd>
              </div>
            </dl>
          </div>
        </HelpHint>
      </div>
      <dl class="mt-4 grid grid-cols-2 gap-x-6 gap-y-4 sm:grid-cols-4 xl:grid-cols-7">
        <div v-for="metric in metrics" :key="metric.label" class="min-w-0">
          <dt class="text-xs text-muted-foreground">{{ metric.label }}</dt>
          <dd class="mt-1 truncate font-mono text-sm font-semibold">{{ metric.value }}</dd>
        </div>
      </dl>
    </section>

    <section class="px-4 py-4 sm:px-6">
      <RecordMoneySummary :view="costView" />
    </section>

    <section class="px-4 py-4 sm:px-6">
      <h3 class="text-xs font-semibold uppercase tracking-wide text-muted-foreground">{{ t("recordPage.detail.sections.target") }}</h3>
      <dl class="mt-3 grid grid-cols-1 gap-x-6 gap-y-3 sm:grid-cols-2 xl:grid-cols-4">
        <div v-if="record.logical_model"><dt class="text-xs text-muted-foreground">{{ t("recordPage.detail.fields.logicalModel") }}</dt><dd class="mt-1 text-sm">{{ record.logical_model.public_name }}</dd></div>
        <div v-if="requestIdentity?.fullName"><dt class="text-xs text-muted-foreground">{{ t("recordPage.detail.fields.requestedModel") }}</dt><dd class="mt-1 font-mono text-xs">{{ requestIdentity.fullName }}</dd></div>
        <div v-if="record.target"><dt class="text-xs text-muted-foreground">{{ t("recordPage.detail.fields.provider") }}</dt><dd class="mt-1 text-sm">{{ record.target.provider.name }}</dd></div>
        <div v-if="record.target"><dt class="text-xs text-muted-foreground">{{ t("recordPage.detail.fields.model") }}</dt><dd class="mt-1 font-mono text-xs">{{ record.target.model.public_name }}</dd></div>
        <div v-if="record.target"><dt class="text-xs text-muted-foreground">{{ t("recordPage.detail.fields.realModel") }}</dt><dd class="mt-1 font-mono text-xs">{{ record.target.model.upstream_model_name }}</dd></div>
        <div v-if="record.target?.channel_api"><dt class="text-xs text-muted-foreground">{{ t("recordPage.detail.fields.channelApi") }}</dt><dd class="mt-1 font-mono text-xs">{{ record.target.channel_api.identity.api.channel_type }} · {{ record.target.channel_api.identity.api.api_id }}</dd></div>
        <div v-if="record.target?.channel_api"><dt class="text-xs text-muted-foreground">{{ t("recordPage.detail.fields.selectionReason") }}</dt><dd class="mt-1 font-mono text-xs">{{ record.target.channel_api.selection_reason }}</dd></div>
        <div v-if="record.target?.channel_api"><dt class="text-xs text-muted-foreground">{{ t("recordPage.detail.fields.requestContract") }}</dt><dd class="mt-1 font-mono text-xs">{{ record.target.channel_api.identity.request_contract }} · rules v{{ record.target.channel_api.identity.rules_version }}</dd></div>
        <div v-if="record.target?.channel_api?.provider_credential"><dt class="text-xs text-muted-foreground">{{ t("recordPage.detail.fields.providerCredential") }}</dt><dd class="mt-1 font-mono text-xs">{{ record.target.channel_api.provider_credential.key_prefix }}••••{{ record.target.channel_api.provider_credential.key_last4 }}</dd></div>
        <div v-if="record.target?.channel_api?.request_patch"><dt class="text-xs text-muted-foreground">{{ t("recordPage.detail.fields.requestPatch") }}</dt><dd class="mt-1 font-mono text-xs">{{ record.target.channel_api.request_patch.executable ? t("common.yes") : t("common.no") }} · {{ record.target.channel_api.request_patch.has_conflicts ? t("recordPage.detail.fields.hasConflicts") : t("recordPage.detail.fields.noConflicts") }}</dd></div>
        <div><dt class="text-xs text-muted-foreground">{{ t("recordPage.detail.fields.apiKey") }}</dt><dd class="mt-1 text-sm">{{ record.api_key.name }}</dd></div>
        <div><dt class="text-xs text-muted-foreground">{{ t("recordPage.detail.fields.downstreamProtocol") }}</dt><dd class="mt-1 text-sm">{{ record.request.downstream_protocol }}<span v-if="record.upstream.protocol"> → {{ record.upstream.protocol }}</span></dd></div>
      </dl>
    </section>

    <section v-if="billingRows.length || costError" class="px-4 py-4 sm:px-6">
      <div class="flex items-center justify-between gap-3">
        <h3 class="text-xs font-semibold uppercase tracking-wide text-muted-foreground">{{ t("recordPage.detail.usagePricing") }}</h3>
        <Button v-if="costError" variant="ghost" size="sm" @click="$emit('retryCost')">{{ t("common.retry") }}</Button>
      </div>
      <div v-if="costLoading" class="mt-4 flex items-center text-xs text-muted-foreground"><Loader2 class="mr-2 size-4 animate-spin" />{{ t("recordPage.cost.loading") }}</div>
      <div v-else-if="billingRows.length" class="mt-3 overflow-hidden border-y border-border">
        <Table>
          <TableHeader><TableRow class="bg-muted/50 hover:bg-muted/50"><TableHead>{{ t("recordPage.cost.fields.meter") }}</TableHead><TableHead>{{ t("recordPage.cost.fields.usageQuantity") }}</TableHead><TableHead>{{ t("recordPage.cost.fields.unitPrice") }}</TableHead><TableHead>{{ t("recordPage.cost.fields.adjustmentFactor") }}</TableHead><TableHead class="text-right">{{ t("recordPage.cost.fields.lineAmount") }}</TableHead></TableRow></TableHeader>
          <TableBody>
            <TableRow v-for="row in billingRows" :key="row.meter">
              <TableCell class="font-medium">{{ meterLabel(row.meter) }}</TableCell>
              <TableCell class="font-mono text-xs">{{ integer(row.quantity) }}</TableCell>
              <TableCell class="font-mono text-xs">{{ row.line ? unitPrice(row.line) : "" }}</TableCell>
              <TableCell class="font-mono text-xs">{{ row.line ? adjustment(row.line) : "" }}</TableCell>
              <TableCell class="text-right font-mono text-xs font-medium">{{ row.line ? formatPicoAmount(row.line.amount_picos, row.line.currency) : t("recordPage.detail.unpriced") }}</TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>
    </section>
  </div>
  <div v-else class="px-6 py-16 text-center text-sm text-muted-foreground">{{ t("recordPage.detail.noRecord") }}</div>
</template>
