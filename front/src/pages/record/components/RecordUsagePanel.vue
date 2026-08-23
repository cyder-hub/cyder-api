<template>
  <section class="px-4 py-5 sm:px-6">
    <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
      <div>
        <h3 class="text-sm font-semibold text-gray-900">
          {{ t("recordPage.usage.title") }}
        </h3>
        <p class="mt-1 max-w-2xl text-xs leading-5 text-gray-500">
          {{ t("recordPage.usage.description") }}
        </p>
      </div>
      <Button
        variant="outline"
        size="sm"
        class="w-full sm:w-auto"
        @click="$emit('open-diagnostics')"
      >
        <Activity class="mr-1.5 h-4 w-4" />
        {{ t("recordPage.usage.openDiagnostics") }}
      </Button>
    </div>

    <div
      v-if="!fact"
      class="mt-4 flex items-start gap-3 rounded-lg border border-gray-200 bg-gray-50 px-4 py-3"
    >
      <CircleSlash2 class="mt-0.5 h-4 w-4 shrink-0 text-gray-400" />
      <div>
        <p class="text-sm font-medium text-gray-800">
          {{ t("recordPage.usage.noFactTitle") }}
        </p>
        <p class="mt-1 text-xs leading-5 text-gray-500">
          {{
            t(
              record.request.operation === "MODELS_LIST"
                ? "recordPage.usage.noFactNotApplicable"
                : "recordPage.usage.noFactNoDispatch",
            )
          }}
        </p>
      </div>
    </div>

    <template v-else>
      <div class="mt-4 flex flex-wrap gap-2">
        <Badge variant="outline">{{ statusLabel(fact.billability) }}</Badge>
        <Badge
          variant="outline"
          :class="
            fact.completeness === 'COMPLETE'
              ? 'border-emerald-200 bg-emerald-50 text-emerald-700'
              : 'border-amber-200 bg-amber-50 text-amber-800'
          "
        >
          {{ statusLabel(fact.completeness) }}
        </Badge>
        <Badge
          variant="outline"
          :class="
            fact.finality === 'FINAL'
              ? 'border-gray-200 bg-gray-50 text-gray-700'
              : 'border-amber-200 bg-amber-50 text-amber-800'
          "
        >
          {{ statusLabel(fact.finality) }}
        </Badge>
        <Badge
          v-if="fact.derived.token_usage_gap"
          variant="outline"
          class="border-amber-200 bg-amber-50 text-amber-800"
        >
          <CircleAlert class="h-3 w-3" />
          {{ t("recordPage.usage.tokenGap") }}
        </Badge>
      </div>

      <p
        v-if="needsAttention"
        class="mt-3 rounded-md border border-amber-100 bg-amber-50 px-3 py-2 text-xs leading-5 text-amber-900"
      >
        {{ t("recordPage.usage.incompleteNotice") }}
      </p>

      <dl class="mt-4 grid grid-cols-2 gap-2 lg:grid-cols-4">
        <SummaryCard
          :label="t('recordPage.usage.summary.observedTotal')"
          :value="derivedQuantity(fact.derived.total_tokens)"
        />
        <SummaryCard
          :label="t('recordPage.usage.summary.knownLowerBound')"
          :value="derivedQuantity(fact.derived.known_token_lower_bound)"
        />
        <SummaryCard
          :label="t('recordPage.usage.summary.totalInput')"
          :value="derivedQuantity(fact.derived.total_input_tokens)"
        />
        <SummaryCard
          :label="t('recordPage.usage.summary.schemaVersion')"
          :value="String(fact.schema_version)"
        />
      </dl>

      <div class="mt-5 grid gap-5 xl:grid-cols-2">
        <UsageGroup :title="t('recordPage.usage.groups.tokens')">
          <UsageEvidenceRow
            v-for="key in TOKEN_METER_KEYS"
            :key="key"
            :label="fieldLabel(key)"
            :evidence="fact.meters[key]"
          />
        </UsageGroup>

        <UsageGroup :title="t('recordPage.usage.groups.activity')">
          <UsageEvidenceRow
            v-for="key in ACTIVITY_METER_KEYS"
            :key="key"
            :label="fieldLabel(key)"
            :evidence="fact.meters[key]"
          />
        </UsageGroup>
      </div>

      <div class="mt-5">
        <UsageGroup :title="t('recordPage.usage.groups.details')">
          <template #description>
            <span class="inline-flex items-start gap-1.5">
              <Info class="mt-0.5 h-3.5 w-3.5 shrink-0" />
              {{ t("recordPage.usage.reasoningIncluded") }}
            </span>
          </template>
          <UsageEvidenceRow
            v-for="key in USAGE_DETAIL_KEYS"
            :key="key"
            :label="fieldLabel(key)"
            :evidence="fact.details[key]"
          />
        </UsageGroup>
      </div>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, defineComponent, h, type PropType } from "vue";
import { useI18n } from "vue-i18n";
import { Activity, CircleAlert, CircleSlash2, Info } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type {
  RequestRecordDetail,
  UsageEvidence,
} from "@/services/types";
import {
  ACTIVITY_METER_KEYS,
  TOKEN_METER_KEYS,
  USAGE_DETAIL_KEYS,
  isSafeUsageInteger,
  usageEvidenceState,
  usageFactNeedsAttention,
} from "../composables/usagePresentation";

const props = defineProps<{
  record: RequestRecordDetail;
}>();

defineEmits<{
  "open-diagnostics": [];
}>();

const { t } = useI18n();
const fact = computed(() => props.record.usage_fact);
const needsAttention = computed(
  () => fact.value !== null && usageFactNeedsAttention(fact.value),
);
const numberFormatter = new Intl.NumberFormat();

const statusLabel = (status: string) => t(`recordPage.usage.status.${status}`);
const fieldLabel = (key: string) => t(`recordPage.usage.fields.${key}`);
const derivedQuantity = (quantity: number | null) => {
  if (quantity === null) return t("recordPage.usage.states.UNAVAILABLE");
  if (!isSafeUsageInteger(quantity)) {
    return t("recordPage.usage.states.UNSAFE_INTEGER");
  }
  return numberFormatter.format(quantity);
};
const evidenceQuantity = (evidence: UsageEvidence | null) => {
  const state = usageEvidenceState(evidence);
  if (state === "NOT_APPLICABLE" || state === "UNAVAILABLE") {
    return t(`recordPage.usage.states.${state}`);
  }
  if (!evidence || !isSafeUsageInteger(evidence.quantity)) {
    return t("recordPage.usage.states.UNSAFE_INTEGER");
  }
  return numberFormatter.format(evidence.quantity);
};
const evidenceSource = (evidence: UsageEvidence | null) => {
  if (evidence === null) return null;
  return t(`recordPage.usage.sources.${evidence.source}`);
};

const SummaryCard = defineComponent({
  props: {
    label: { type: String, required: true },
    value: { type: String, required: true },
  },
  setup(cardProps) {
    return () =>
      h("div", { class: "rounded-lg border border-gray-200 bg-gray-50 px-3 py-3" }, [
        h("dt", { class: "text-[11px] font-medium text-gray-500" }, cardProps.label),
        h("dd", { class: "mt-1 font-mono text-sm font-semibold text-gray-900" }, cardProps.value),
      ]);
  },
});

const UsageGroup = defineComponent({
  props: { title: { type: String, required: true } },
  setup(groupProps, { slots }) {
    return () =>
      h("div", { class: "overflow-hidden rounded-lg border border-gray-200" }, [
        h("div", { class: "border-b border-gray-100 bg-gray-50 px-3 py-2.5" }, [
          h("h4", { class: "text-xs font-semibold text-gray-800" }, groupProps.title),
          slots.description?.().length
            ? h("p", { class: "mt-1 text-[11px] leading-4 text-gray-500" }, slots.description())
            : null,
        ]),
        h("dl", { class: "divide-y divide-gray-100" }, slots.default?.()),
      ]);
  },
});

const UsageEvidenceRow = defineComponent({
  props: {
    label: { type: String, required: true },
    evidence: {
      type: Object as PropType<UsageEvidence | null>,
      default: null,
    },
  },
  setup(rowProps) {
    return () => {
      const state = usageEvidenceState(rowProps.evidence);
      const source = evidenceSource(rowProps.evidence);
      return h(
        "div",
        { class: "flex items-center justify-between gap-3 px-3 py-2.5" },
        [
          h("dt", { class: "min-w-0 text-xs text-gray-600" }, rowProps.label),
          h("dd", { class: "flex shrink-0 items-center gap-2 text-right" }, [
            h(
              "span",
              {
                class: [
                  "font-mono text-xs font-medium",
                  state === "UNAVAILABLE" ? "text-amber-700" : "text-gray-900",
                ],
              },
              evidenceQuantity(rowProps.evidence),
            ),
            source
              ? h(
                  "span",
                  {
                    class:
                      "hidden rounded border border-gray-200 bg-white px-1.5 py-0.5 text-[10px] text-gray-500 sm:inline",
                  },
                  source,
                )
              : null,
          ]),
        ],
      );
    };
  },
});
</script>
