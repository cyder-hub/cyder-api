<template>
  <section class="px-4 py-4 sm:px-6">
    <div class="flex items-center justify-between gap-3">
      <h3 class="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
        {{ t("recordPage.usage.title") }}
      </h3>
      <Button variant="ghost" size="sm" @click="$emit('open-diagnostics')">
        {{ t("recordPage.usage.openDiagnostics") }}
      </Button>
    </div>

    <p v-if="!fact" class="mt-3 text-sm text-muted-foreground">
      {{ t("recordPage.usage.noFactTitle") }}
    </p>

    <template v-else>
      <div class="mt-3 flex flex-wrap gap-1.5">
        <Badge variant="outline">{{ statusLabel(fact.billability) }}</Badge>
        <Badge variant="outline">{{ statusLabel(fact.completeness) }}</Badge>
        <Badge variant="outline">{{ statusLabel(fact.finality) }}</Badge>
        <Badge v-if="fact.derived.token_usage_gap" variant="outline" class="border-amber-200 bg-amber-50 text-amber-800">
          {{ t("recordPage.usage.tokenGap") }}
        </Badge>
      </div>

      <dl class="mt-3 grid grid-cols-2 gap-x-6 gap-y-3 sm:grid-cols-4">
        <SummaryValue :label="t('recordPage.usage.summary.totalInput')" :value="quantity(fact.derived.total_input_tokens)" />
        <SummaryValue :label="t('recordPage.table.output')" :value="quantity(fact.meters.token_output?.quantity ?? null)" />
        <SummaryValue :label="t('recordPage.usage.summary.observedTotal')" :value="quantity(fact.derived.total_tokens)" />
        <SummaryValue :label="t('recordPage.usage.summary.knownLowerBound')" :value="quantity(fact.derived.known_token_lower_bound)" />
      </dl>

      <dl v-if="usageRows.length" class="mt-4 divide-y divide-border border-y border-border">
        <div v-for="row in usageRows" :key="row.key" class="flex items-center justify-between gap-4 py-2 text-xs">
          <dt class="text-muted-foreground">{{ row.label }}</dt>
          <dd class="flex items-center gap-2 font-mono">
            <span>{{ row.value }}</span>
            <span class="text-muted-foreground">{{ row.source }}</span>
          </dd>
        </div>
      </dl>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, defineComponent, h } from "vue";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { RequestRecordDetail, UsageEvidence } from "@/services/types";
import { ACTIVITY_METER_KEYS, TOKEN_METER_KEYS, USAGE_DETAIL_KEYS, isSafeUsageInteger } from "../composables/usagePresentation";

const props = defineProps<{ record: RequestRecordDetail }>();
defineEmits<{ "open-diagnostics": [] }>();
const { t } = useI18n();
const fact = computed(() => props.record.usage_fact);
const formatter = new Intl.NumberFormat();
const statusLabel = (status: string) => t(`recordPage.usage.status.${status}`);
const quantity = (value: number | null) =>
  value === null || !isSafeUsageInteger(value) ? t("recordPage.usage.states.UNAVAILABLE") : formatter.format(value);
const evidenceValue = (evidence: UsageEvidence) => quantity(evidence.quantity);
const usageRows = computed(() => {
  const value = fact.value;
  if (!value) return [];
  const meterRows = [...TOKEN_METER_KEYS, ...ACTIVITY_METER_KEYS].flatMap((key) => {
    const evidence = value.meters[key];
    return evidence ? [{ key, label: t(`recordPage.usage.fields.${key}`), value: evidenceValue(evidence), source: t(`recordPage.usage.sources.${evidence.source}`) }] : [];
  });
  const detailRows = USAGE_DETAIL_KEYS.flatMap((key) => {
    const evidence = value.details[key];
    return evidence ? [{ key, label: t(`recordPage.usage.fields.${key}`), value: evidenceValue(evidence), source: t(`recordPage.usage.sources.${evidence.source}`) }] : [];
  });
  return [...meterRows, ...detailRows];
});

const SummaryValue = defineComponent({
  props: { label: { type: String, required: true }, value: { type: String, required: true } },
  setup(valueProps) {
    return () => h("div", { class: "min-w-0" }, [
      h("dt", { class: "text-xs text-muted-foreground" }, valueProps.label),
      h("dd", { class: "mt-1 font-mono text-sm font-semibold" }, valueProps.value),
    ]);
  },
});
</script>
