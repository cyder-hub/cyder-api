<script setup lang="ts">
import { computed } from "vue";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { useAppI18n } from "@/i18n";
import { selectorId } from "@/pages/rate-card/composables/pricingProfileEditor";
import type { SelfPriceItem, SelfScenePrice } from "@/services/types/selfModels";
import type { ImageSpecKey } from "@/services/types/rateCards";
import { formatIntegerString, formatPicoAmountString } from "@/utils/exactAmounts";

const props = defineProps<{ scene: SelfScenePrice }>();
const { t } = useAppI18n();
type PriceProfile = SelfScenePrice['profiles'][number];
const profiles = computed<PriceProfile[]>(() => {
  const standard = props.scene.profiles?.find(value => value.kind === 'PERIODIC_DEFAULT' || value.kind === 'STANDARD');
  const alternate = props.scene.profiles?.find(value => value.kind === 'PERIODIC_ALTERNATE');
  return standard ? [standard, ...(alternate ? [alternate] : [])] : [{kind:'STANDARD',bands:props.scene.bands,tier_basis:props.scene.tier_basis}];
});
const bands = computed(() => profiles.value[0]?.bands ?? []);
const rows = computed(() => bands.value[0]?.items ?? []);
function bandTitle(index: number): string {
  return index === 0 ? t("selfModels.priceValue") : t("rateCardEditPage.timeline.tierMinimum", { count: formatIntegerString(bands.value[index]!.min_basis_quantity) ?? "/" });
}
// The validated profiles share canonical selector, spec and tier ordering.
function itemAt(profile: PriceProfile, bandIndex: number, itemIndex: number): SelfPriceItem | undefined { return profile.bands[bandIndex]?.items[itemIndex]; }
function meterLabel(item: SelfPriceItem): string {
  const id = selectorId(item.selector);
  return id ? t(`rateCardV2.selectors.${id}`) : t("selfModels.otherMeter");
}
function amount(value: string | null | undefined, item: SelfPriceItem): string {
  const text = formatPicoAmountString(value);
  if (text === null) return "/";
  if (item.unit === "MILLION_TOKENS") return text;
  return `${props.scene.currency === 'CNY' ? '¥' : '$'}${text}/${t(selectorId(item.selector) === 'request' ? 'selfModels.requestUnit' : 'selfModels.imageUnit')}`;
}
function unitAmount(item: SelfPriceItem | undefined): string { return item ? amount(item.flat_amount_picos, item) : "/"; }
function specLabel(spec: ImageSpecKey): string {
  return [spec.width !== null && spec.height !== null ? `${spec.width}×${spec.height}` : "", spec.resolution_tier?.value, spec.quality?.value].filter(Boolean).join(" · ") || t("selfModels.unknownSpec");
}
</script>

<template>
  <div data-self-price-matrix class="min-w-0 overflow-x-auto">
    <Table class="text-xs [&_td]:px-2 [&_td]:py-1.5 [&_th]:h-7 [&_th]:px-2 [&_th]:text-xs">
      <TableHeader><TableRow><TableHead>{{ t("selfModels.priceName") }}</TableHead><TableHead v-for="(_band, index) in bands" :key="index" class="whitespace-nowrap text-right">{{ bandTitle(index) }}</TableHead></TableRow></TableHeader>
      <TableBody>
        <template v-for="(item, itemIndex) in rows" :key="itemIndex">
          <TableRow v-if="!item.spec_dimensions" data-self-price-row><TableCell class="whitespace-normal text-muted-foreground">{{ meterLabel(item) }}</TableCell><TableCell v-for="(_band, index) in bands" :key="index" class="text-right font-medium tabular-nums" data-self-price-cell><div class="grid gap-1"><span v-for="profile in profiles" :key="profile.kind" :data-self-price-profile="profile.kind" :class="{'text-muted-foreground':profile.kind === 'PERIODIC_ALTERNATE'}">{{ unitAmount(itemAt(profile, index, itemIndex)) }}</span></div></TableCell></TableRow>
          <template v-else>
            <TableRow v-for="(spec, specIndex) in item.spec_rows" :key="specIndex" data-self-price-row><TableCell class="whitespace-normal text-muted-foreground">{{ meterLabel(item) }} · {{ specLabel(spec.spec) }}</TableCell><TableCell v-for="(_band, index) in bands" :key="index" class="text-right font-medium tabular-nums" data-self-price-cell><div class="grid gap-1"><span v-for="profile in profiles" :key="profile.kind" :data-self-price-profile="profile.kind" :class="{'text-muted-foreground':profile.kind === 'PERIODIC_ALTERNATE'}">{{ amount(itemAt(profile, index, itemIndex)?.spec_rows[specIndex]?.amount_picos, item) }}</span></div></TableCell></TableRow>
            <TableRow v-if="item.unmatched_spec_default_amount_picos !== null" data-self-price-row><TableCell class="text-muted-foreground">{{ meterLabel(item) }} · {{ t("selfModels.otherSpec") }}</TableCell><TableCell v-for="(_band, index) in bands" :key="index" class="text-right font-medium tabular-nums" data-self-price-cell><div class="grid gap-1"><span v-for="profile in profiles" :key="profile.kind" :data-self-price-profile="profile.kind" :class="{'text-muted-foreground':profile.kind === 'PERIODIC_ALTERNATE'}">{{ amount(itemAt(profile, index, itemIndex)?.unmatched_spec_default_amount_picos, item) }}</span></div></TableCell></TableRow>
          </template>
        </template>
      </TableBody>
    </Table>
  </div>
</template>
