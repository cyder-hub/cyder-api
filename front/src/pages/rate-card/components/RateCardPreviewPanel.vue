<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Calculator, Loader2 } from "lucide-vue-next";

import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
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
  UsageMeter,
  UsageSample,
} from "@/services/types";
import { usageMeterLabel } from "@/utils/usageMeter";
import { formatPicoAmount } from "../composables/rateCardNumbers";
import {
  defaultPreviewSource,
  rateCardPreviewPresets,
  type RateCardPreviewPresetKey,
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

const { t } = useI18n();
const source = ref<string>(defaultPreviewSource(props.versions));
const requestOutcome = ref<RequestOutcome>("UPSTREAM_SUCCESS");
const preset = ref<RateCardPreviewPresetKey>("normal");
const presets = computed(() => rateCardPreviewPresets(props.modelKind));
const selectedPreset = computed(() =>
  presets.value.find((item) => item.key === preset.value) ?? presets.value[0]!,
);
const selectedUsage = computed(() =>
  Object.entries(selectedPreset.value.usage)
    .filter((entry): entry is [UsageMeter, number] => typeof entry[1] === "number" && entry[1] > 0)
    .map(([meter, value]) => ({ meter, value })),
);

const meterLabel = (meter: UsageMeter) => usageMeterLabel(meter, t);

watch(
  () => props.versions,
  (versions) => {
    if (source.value !== "INLINE" && !versions.some((version) => String(version.id) === source.value)) {
      source.value = defaultPreviewSource(versions);
    }
  },
  { deep: true },
);
watch(() => props.modelKind, () => { preset.value = "normal"; });

function run(): void {
  const selectedSource = source.value === "INLINE" ? "INLINE" : Number(source.value);
  if (selectedSource !== "INLINE" && (!Number.isSafeInteger(selectedSource) || selectedSource <= 0)) return;
  emit("preview", {
    source: selectedSource,
    usage: { ...selectedPreset.value.usage },
    requestOutcome: requestOutcome.value,
  });
}

function selectPreset(value: unknown): void {
  preset.value = String(value) as RateCardPreviewPresetKey;
  if (props.result) run();
}

function selectSource(value: unknown): void {
  source.value = String(value);
  if (props.result) run();
}

function selectOutcome(value: unknown): void {
  requestOutcome.value = String(value) as RequestOutcome;
  if (props.result) run();
}

function amount(value: number | null): string {
  if (value === null) return "—";
  try {
    return formatPicoAmount(value);
  } catch {
    return "—";
  }
}

function factor(value: number): string {
  return new Intl.NumberFormat(undefined, { maximumFractionDigits: 6 }).format(value / 1_000_000);
}
</script>

<template>
  <section class="space-y-4 border-y border-border py-5">
    <h2 class="text-sm font-semibold text-foreground">{{ t("rateCardEditPage.preview.title") }}</h2>
    <div class="flex flex-col gap-3 sm:flex-row sm:items-end">
      <div v-if="versions.length" class="min-w-0 flex-1">
        <Label for="rate-card-preview-source">{{ t("rateCardEditPage.preview.source") }}</Label>
        <Select :model-value="source" @update:model-value="selectSource">
          <SelectTrigger id="rate-card-preview-source" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="INLINE">{{ t("rateCardEditPage.preview.inlinePricing") }}</SelectItem>
            <SelectItem v-for="version in versions" :key="version.id" :value="String(version.id)">
              v{{ version.version_no }} · {{ t(`rateCardVersion.phase.${version.phase}`) }}
            </SelectItem>
          </SelectContent>
        </Select>
      </div>
      <div class="min-w-0 flex-1">
        <Label for="rate-card-preview-preset">{{ t("rateCardEditPage.preview.preset") }}</Label>
        <Select :model-value="preset" @update:model-value="selectPreset">
          <SelectTrigger id="rate-card-preview-preset" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem v-for="item in presets" :key="item.key" :value="item.key">
              {{ t(`rateCardNewPage.presets.${item.key}`) }}
            </SelectItem>
          </SelectContent>
        </Select>
      </div>
      <div class="min-w-0 flex-1">
        <Label for="rate-card-preview-outcome">{{ t("rateCardEditPage.preview.outcome") }}</Label>
        <Select :model-value="requestOutcome" @update:model-value="selectOutcome">
          <SelectTrigger id="rate-card-preview-outcome" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="UPSTREAM_SUCCESS">{{ t("rateCardOutcome.UPSTREAM_SUCCESS") }}</SelectItem>
            <SelectItem value="UPSTREAM_DISPATCHED_ONLY">{{ t("rateCardOutcome.UPSTREAM_DISPATCHED_ONLY") }}</SelectItem>
          </SelectContent>
        </Select>
      </div>
    </div>

    <div>
      <p class="text-xs font-medium text-muted-foreground">{{ t("rateCardEditPage.preview.selectedUsage") }}</p>
      <div class="mt-2 flex flex-wrap gap-x-5 gap-y-2 text-sm">
        <span v-for="item in selectedUsage" :key="item.meter">
          {{ meterLabel(item.meter) }} <strong class="ml-1 font-mono tabular-nums">{{ item.value }}</strong>
        </span>
      </div>
    </div>

    <p v-if="error" class="border-y border-destructive/20 bg-destructive/5 py-3 text-sm text-destructive">{{ error }}</p>
    <div class="flex justify-end gap-2">
      <Button v-if="loading" variant="outline" @click="emit('cancel')">{{ t("common.cancel") }}</Button>
      <Button :disabled="loading" @click="run">
        <Loader2 v-if="loading" class="h-4 w-4 animate-spin" />
        <Calculator v-else class="h-4 w-4" />
        {{ t("rateCardEditPage.preview.run") }}
      </Button>
    </div>

    <div v-if="result" class="space-y-3 border-t border-border pt-4">
      <div class="flex flex-wrap items-end justify-between gap-3">
        <div class="flex flex-wrap gap-x-5 gap-y-1 text-xs text-muted-foreground">
          <span>{{ t("rateCardEditPage.preview.coverage") }}：{{ t(`rateCardEditPage.preview.coverageValues.${result.coverage}`) }}</span>
          <span>{{ t("rateCardEditPage.preview.profile") }}：{{ t(`rateCardEditPage.preview.profileValues.${result.selected_profile}`) }}</span>
          <span v-if="result.adjustment_factor_ppm !== 1_000_000">{{ t("rateCardEditPage.preview.adjustment") }}：{{ factor(result.adjustment_factor_ppm) }}</span>
        </div>
        <div class="text-right">
          <p class="text-xs text-muted-foreground">{{ t("rateCardEditPage.preview.total") }}</p>
          <p class="mt-1 font-mono text-lg font-semibold">{{ amount(result.total_amount_picos) }} {{ result.currency }}</p>
        </div>
      </div>
      <div v-if="result.issues.length" class="border-y border-amber-200 bg-amber-50/60 py-3 text-sm text-amber-800">
        <p v-for="(issue, index) in result.issues" :key="index">
          {{ t(`rateCardPricingIssue.${issue.kind}`) }}<span v-if="issue.meter"> · {{ meterLabel(issue.meter) }}</span>
        </p>
      </div>
      <div class="app-scroll-x">
        <Table class="min-w-[680px] text-xs">
          <TableHeader>
            <TableRow class="hover:bg-transparent">
              <TableHead>{{ t("rateCardEditPage.preview.meter") }}</TableHead>
              <TableHead>{{ t("rateCardEditPage.preview.usage") }}</TableHead>
              <TableHead>{{ t("rateCardEditPage.preview.quote") }}</TableHead>
              <TableHead>{{ t("rateCardEditPage.preview.calculation") }}</TableHead>
              <TableHead class="text-right">{{ t("rateCardEditPage.preview.amount") }}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow v-for="line in result.lines.filter((item) => (item.observed_usage_quantity ?? 0) > 0)" :key="line.meter">
              <TableCell class="font-medium">{{ meterLabel(line.meter) }}</TableCell>
              <TableCell class="font-mono tabular-nums">{{ line.observed_usage_quantity }}</TableCell>
              <TableCell class="font-mono">{{ line.formula ? `${amount(line.formula.quoted_amount_picos)} ${result.currency} / ${line.formula.pricing_quantity}` : "—" }}</TableCell>
              <TableCell class="font-mono text-muted-foreground">
                <template v-if="line.formula">{{ line.formula.usage_quantity }} × {{ amount(line.formula.quoted_amount_picos) }} ÷ {{ line.formula.pricing_quantity }}<span v-if="line.formula.adjustment_factor_ppm !== 1_000_000"> × {{ factor(line.formula.adjustment_factor_ppm) }}</span></template>
                <template v-else>—</template>
              </TableCell>
              <TableCell class="text-right font-mono font-medium">{{ amount(line.amount_picos) }} {{ result.currency }}</TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>
    </div>
  </section>
</template>
