<script setup lang="ts">
import { computed, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Calculator, Loader2 } from "lucide-vue-next";

import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type {
  ModelKind,
  PricingPreviewResult,
  RateCardVersionDetail,
  RequestOutcome,
  UsageSample,
} from "@/services/types";
import { formatPicoAmount } from "../composables/rateCardNumbers";
import { applicableRateCardMeters } from "../composables/pricingProfileEditor";
import {
  buildPreviewUsage,
  createPreviewUsageInputs,
  defaultPreviewSource,
} from "../composables/rateCardEditState";

const props = defineProps<{
  modelKind: ModelKind;
  versions: RateCardVersionDetail[];
  loading: boolean;
  error: string | null;
  result: PricingPreviewResult | null;
}>();
const emit = defineEmits<{
  preview: [input: { source: "INLINE" | number; usage: UsageSample; requestOutcome: RequestOutcome }];
  cancel: [];
}>();

const usageInputs = reactive(createPreviewUsageInputs());
const { t } = useI18n();
const source = ref<string>(defaultPreviewSource(props.versions));
const requestOutcome = ref<RequestOutcome>("UPSTREAM_SUCCESS");
const inputError = ref<string | null>(null);
const meters = computed(() => applicableRateCardMeters(props.modelKind));

watch(
  () => props.versions,
  (versions) => {
    if (source.value !== "INLINE" && !versions.some((version) => String(version.id) === source.value)) {
      source.value = defaultPreviewSource(versions);
    }
  },
  { deep: true },
);

function run(): void {
  const usage = buildPreviewUsage(usageInputs, meters.value);
  if (!usage.ok) {
    inputError.value = t("rateCardEditPage.preview.invalidUsage", { meter: usage.meter });
    return;
  }
  inputError.value = null;
  const selectedSource = source.value === "INLINE" ? "INLINE" : Number(source.value);
  if (selectedSource !== "INLINE" && (!Number.isSafeInteger(selectedSource) || selectedSource <= 0)) {
    inputError.value = t("rateCardEditPage.preview.sourceRequired");
    return;
  }
  emit("preview", {
    source: selectedSource,
    usage: usage.usage,
    requestOutcome: requestOutcome.value,
  });
}

function amount(value: number | null): string {
  if (value === null) return "—";
  try {
    return formatPicoAmount(value);
  } catch {
    return "UNSAFE";
  }
}
</script>

<template>
  <section class="space-y-4 rounded-xl border border-gray-200 bg-white p-4 sm:p-6">
    <div>
      <h2 class="text-base font-semibold text-gray-900">{{ $t("rateCardEditPage.preview.title") }}</h2>
      <p class="mt-1 text-sm text-gray-500">{{ $t("rateCardEditPage.preview.hint") }}</p>
    </div>
    <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
      <div>
        <Label for="rate-card-preview-source">{{ $t("rateCardEditPage.preview.source") }}</Label>
        <Select v-model="source">
          <SelectTrigger id="rate-card-preview-source" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="INLINE">{{ $t("rateCardEditPage.preview.inlinePricing") }}</SelectItem>
            <SelectItem v-for="version in versions" :key="version.id" :value="String(version.id)">
              v{{ version.version_no }} · {{ $t(`rateCardVersion.phase.${version.phase}`) }}
            </SelectItem>
          </SelectContent>
        </Select>
      </div>
      <div>
        <Label for="rate-card-preview-outcome">{{ $t("rateCardEditPage.preview.outcome") }}</Label>
        <Select v-model="requestOutcome">
          <SelectTrigger id="rate-card-preview-outcome" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="UPSTREAM_SUCCESS">{{ $t("rateCardOutcome.UPSTREAM_SUCCESS") }}</SelectItem>
            <SelectItem value="UPSTREAM_DISPATCHED_ONLY">{{ $t("rateCardOutcome.UPSTREAM_DISPATCHED_ONLY") }}</SelectItem>
          </SelectContent>
        </Select>
      </div>
    </div>
    <div class="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-3">
      <div v-for="meter in meters" :key="meter" class="rounded-lg border border-gray-200 p-3">
        <Label :for="`preview-${meter}`" class="break-all font-mono text-xs">{{ meter }}</Label>
        <Input :id="`preview-${meter}`" v-model="usageInputs[meter].value" class="mt-2" inputmode="numeric" :disabled="usageInputs[meter].unavailable || meter === 'request.count'" />
        <label class="mt-2 inline-flex items-center gap-2 text-xs text-gray-600">
          <Checkbox v-model="usageInputs[meter].unavailable" :disabled="meter === 'request.count'" />{{ $t("rateCardEditPage.preview.unavailable") }}
        </label>
      </div>
    </div>
    <p v-if="inputError" class="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-700">{{ inputError }}</p>
    <p v-if="error" class="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-700">{{ error }}</p>
    <div class="flex flex-col gap-2 sm:flex-row sm:justify-end">
      <Button v-if="loading" variant="outline" @click="emit('cancel')">{{ $t("common.cancel") }}</Button>
      <Button :disabled="loading" @click="run"><Loader2 v-if="loading" class="h-4 w-4 animate-spin" /><Calculator v-else class="h-4 w-4" />{{ $t("rateCardEditPage.preview.run") }}</Button>
    </div>

    <div v-if="result" class="space-y-3 border-t border-gray-100 pt-4">
      <dl class="grid grid-cols-2 gap-3 sm:grid-cols-4">
        <div class="rounded-lg bg-gray-50 p-3"><dt class="text-xs text-gray-500">{{ $t("rateCardEditPage.preview.coverage") }}</dt><dd class="mt-1 text-sm font-semibold">{{ result.coverage }}</dd></div>
        <div class="rounded-lg bg-gray-50 p-3"><dt class="text-xs text-gray-500">{{ $t("rateCardEditPage.preview.profile") }}</dt><dd class="mt-1 text-sm font-semibold">{{ result.selected_profile }}</dd></div>
        <div class="rounded-lg bg-gray-50 p-3"><dt class="text-xs text-gray-500">{{ $t("rateCardEditPage.preview.adjustment") }}</dt><dd class="mt-1 text-sm font-semibold">{{ result.adjustment_factor_ppm }} ppm</dd></div>
        <div class="rounded-lg bg-gray-900 p-3 text-white"><dt class="text-xs text-gray-300">{{ $t("rateCardEditPage.preview.total") }}</dt><dd class="mt-1 text-sm font-semibold">{{ amount(result.total_amount_picos) }} {{ result.currency }}</dd></div>
      </dl>
      <div v-if="result.issues.length" class="rounded-lg border border-amber-200 bg-amber-50 p-3">
        <p class="text-sm font-semibold text-amber-800">{{ $t("rateCardEditPage.preview.issues") }}</p>
        <ul class="mt-2 space-y-1 text-xs text-amber-700"><li v-for="(issue, index) in result.issues" :key="index">{{ $t(`rateCardPricingIssue.${issue.kind}`) }} · {{ issue.meter ?? "—" }} · {{ issue.overflow_stage ?? "—" }}</li></ul>
      </div>
      <div class="app-scroll-x rounded-lg border border-gray-200">
        <table class="w-full min-w-[680px] text-left text-xs">
          <thead class="bg-gray-50 text-gray-500"><tr><th class="px-3 py-2">{{ $t("rateCardEditPage.preview.meter") }}</th><th class="px-3 py-2">{{ $t("rateCardEditPage.preview.usage") }}</th><th class="px-3 py-2">{{ $t("rateCardEditPage.preview.quote") }}</th><th class="px-3 py-2 text-right">{{ $t("rateCardEditPage.preview.amount") }}</th></tr></thead>
          <tbody><tr v-for="line in result.lines" :key="line.meter" class="border-t border-gray-100"><td class="px-3 py-2 font-mono">{{ line.meter }}</td><td class="px-3 py-2">{{ line.observed_usage_quantity ?? "—" }}</td><td class="px-3 py-2">{{ line.formula ? `${amount(line.formula.quoted_amount_picos)} / ${line.formula.pricing_quantity}` : "—" }}</td><td class="px-3 py-2 text-right font-medium">{{ amount(line.amount_picos) }}</td></tr></tbody>
        </table>
      </div>
    </div>
  </section>
</template>
