<script setup lang="ts">
import { computed } from "vue";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { useAppI18n } from "@/i18n";
import { selectorId } from "@/pages/rate-card/composables/pricingProfileEditor";
import { usePricingQuantityText } from "@/pages/rate-card/composables/pricingQuantity";
import type { SelfPriceItem, SelfScenePrice } from "@/services/types/selfModels";
import type { ImageSpecKey } from "@/services/types/rateCards";
import { formatNumberValue } from "@/utils/number";
import { formatIntegerString, formatPicoAmountString } from "@/utils/exactAmounts";

const props = defineProps<{ scene: SelfScenePrice }>();
const { t } = useAppI18n();
const quantityText = usePricingQuantityText();
const rows = computed(() => props.scene.bands[0]?.items ?? []);
const currency = computed(() => props.scene.currency ?? "");

function bandTitle(index: number): string {
  if (index === 0) return t("rateCardEditPage.editor.base");
  return `${t("rateCardEditPage.editor.tier", { number: index })} · ${t("rateCardV2.bandFrom", { value: formatIntegerString(props.scene.bands[index]!.min_basis_quantity) })}`;
}

function itemAt(bandIndex: number, itemIndex: number): SelfPriceItem | undefined {
  return props.scene.bands[bandIndex]?.items[itemIndex];
}

function meterId(item: SelfPriceItem): ReturnType<typeof selectorId> {
  return selectorId(item.selector);
}

function meterLabel(item: SelfPriceItem): string {
  const id = meterId(item);
  return id ? t(`rateCardV2.selectors.${id}`) : t("selfModels.otherMeter");
}

function perQuantity(item: SelfPriceItem): string {
  const id = meterId(item);
  const quantity = item.unit === "MILLION_TOKENS" ? 1_000_000 : 1;
  return id ? quantityText(id) : t("selfModels.perUnit", { quantity: formatNumberValue(quantity) });
}

function triggerLabel(item: SelfPriceItem): string | null {
  if (meterId(item) !== "request" || item.charge_trigger === null) return null;
  return item.charge_trigger === "UPSTREAM_DISPATCHED"
    ? t("rateCardEditPage.editor.triggerDispatched")
    : t("rateCardEditPage.editor.triggerSuccess");
}

function unitAmount(item: SelfPriceItem | undefined): string {
  if (!item) return t("common.notAvailable");
  if (item.flat_amount_picos !== null) return formatPicoAmountString(item.flat_amount_picos, currency.value) ?? t("common.notAvailable");
  return t("rateCardV2.specRowCount", { count: item.spec_rows.length });
}

function specLabel(spec: ImageSpecKey): string {
  const parts = [
    spec.width !== null && spec.height !== null ? `${spec.width}×${spec.height}` : "",
    spec.resolution_tier ? `${t("rateCardV2.resolutionTier")}: ${spec.resolution_tier.value} (${spec.resolution_tier.namespace})` : "",
    spec.quality ? `${t("rateCardV2.quality")}: ${spec.quality.value} (${spec.quality.namespace})` : "",
  ].filter(Boolean);
  return parts.join(" · ") || t("selfModels.unknownSpec");
}

function specAmount(bandIndex: number, itemIndex: number, specIndex: number): string {
  const amount = itemAt(bandIndex, itemIndex)?.spec_rows[specIndex]?.amount_picos;
  return amount === undefined ? t("common.notAvailable") : formatPicoAmountString(amount, currency.value) ?? t("common.notAvailable");
}

function unmatchedAmount(bandIndex: number, itemIndex: number): string {
  const amount = itemAt(bandIndex, itemIndex)?.unmatched_spec_default_amount_picos;
  return amount === null || amount === undefined ? t("selfModels.unmatchedUnpriced") : formatPicoAmountString(amount, currency.value) ?? t("common.notAvailable");
}

function dimensionText(item: SelfPriceItem): string | null {
  const dimensions = item.spec_dimensions;
  if (!dimensions) return null;
  return t("rateCardV2.dimensionSummary", {
    pixel: t(dimensions.pixel_size ? "common.yes" : "common.no"),
    resolution: t(dimensions.resolution_tier ? "common.yes" : "common.no"),
    quality: t(dimensions.quality ? "common.yes" : "common.no"),
  });
}
</script>

<template>
  <div data-self-price-matrix class="space-y-3">
    <div class="hidden max-w-full overflow-x-auto rounded-lg border border-gray-200 md:block">
      <Table class="text-xs">
        <TableHeader><TableRow class="bg-gray-50/80 hover:bg-gray-50/80">
          <TableHead class="min-w-52">{{ t("rateCardEditPage.editor.meter") }}</TableHead>
          <TableHead v-for="(_band, bandIndex) in scene.bands" :key="bandIndex" class="min-w-36">{{ bandTitle(bandIndex) }}</TableHead>
        </TableRow></TableHeader>
        <TableBody>
          <template v-for="(item, itemIndex) in rows" :key="itemIndex">
            <TableRow>
              <TableCell class="whitespace-normal align-top"><p class="font-medium text-gray-900">{{ meterLabel(item) }}</p><p class="mt-1 text-[11px] text-gray-500">{{ perQuantity(item) }}<template v-if="triggerLabel(item)"> · {{ triggerLabel(item) }}</template></p><p v-if="dimensionText(item)" class="mt-1 text-[11px] text-gray-500">{{ dimensionText(item) }}</p></TableCell>
              <TableCell v-for="(_band, bandIndex) in scene.bands" :key="bandIndex" class="font-mono align-top">{{ unitAmount(itemAt(bandIndex, itemIndex)) }}</TableCell>
            </TableRow>
            <template v-if="item.spec_dimensions">
              <TableRow v-for="(spec, specIndex) in item.spec_rows" :key="`${itemIndex}:${specIndex}`" class="bg-gray-50/60 hover:bg-gray-50/60">
                <TableCell class="whitespace-normal pl-6 text-gray-600">{{ specLabel(spec.spec) }}</TableCell>
                <TableCell v-for="(_band, bandIndex) in scene.bands" :key="bandIndex" class="font-mono">{{ specAmount(bandIndex, itemIndex, specIndex) }}</TableCell>
              </TableRow>
              <TableRow class="bg-gray-50/60 hover:bg-gray-50/60">
                <TableCell class="whitespace-normal pl-6 text-gray-600">{{ t("selfModels.otherSpec") }}</TableCell>
                <TableCell v-for="(_band, bandIndex) in scene.bands" :key="bandIndex" class="font-mono">{{ unmatchedAmount(bandIndex, itemIndex) }}</TableCell>
              </TableRow>
            </template>
          </template>
        </TableBody>
      </Table>
    </div>

    <div class="divide-y divide-gray-100 rounded-lg border border-gray-200 md:hidden">
      <section v-for="(item, itemIndex) in rows" :key="itemIndex" class="space-y-2 p-3">
        <div><p class="text-sm font-medium text-gray-900">{{ meterLabel(item) }}</p><p class="mt-1 text-xs text-gray-500">{{ perQuantity(item) }}<template v-if="triggerLabel(item)"> · {{ triggerLabel(item) }}</template></p><p v-if="dimensionText(item)" class="mt-1 text-xs text-gray-500">{{ dimensionText(item) }}</p></div>
        <dl class="space-y-1 text-xs"><div v-for="(_band, bandIndex) in scene.bands" :key="bandIndex" class="flex items-start justify-between gap-3"><dt class="text-gray-500">{{ bandTitle(bandIndex) }}</dt><dd class="text-right font-mono">{{ unitAmount(itemAt(bandIndex, itemIndex)) }}</dd></div></dl>
        <div v-if="item.spec_dimensions" class="space-y-2 border-t border-gray-100 pt-2 text-xs">
          <div v-for="(spec, specIndex) in item.spec_rows" :key="specIndex"><p class="text-gray-700">{{ specLabel(spec.spec) }}</p><dl class="mt-1 space-y-1"><div v-for="(_band, bandIndex) in scene.bands" :key="bandIndex" class="flex items-start justify-between gap-3"><dt class="text-gray-500">{{ bandTitle(bandIndex) }}</dt><dd class="text-right font-mono">{{ specAmount(bandIndex, itemIndex, specIndex) }}</dd></div></dl></div>
          <div><p class="text-gray-700">{{ t("selfModels.otherSpec") }}</p><dl class="mt-1 space-y-1"><div v-for="(_band, bandIndex) in scene.bands" :key="bandIndex" class="flex items-start justify-between gap-3"><dt class="text-gray-500">{{ bandTitle(bandIndex) }}</dt><dd class="text-right font-mono">{{ unmatchedAmount(bandIndex, itemIndex) }}</dd></div></dl></div>
        </div>
      </section>
    </div>
  </div>
</template>
