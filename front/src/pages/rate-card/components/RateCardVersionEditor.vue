<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { ChevronDown, ChevronRight, Clock3, Plus, Scissors, Trash2, X } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import type { ModelKind, UsageMeter } from "@/services/types";
import { usageMeterLabel } from "@/utils/usageMeter";
import { addTier, splitCrossMidnightWindow, type EditablePriceBand, type PricingProfileEditorState } from "../composables/pricingProfileEditor";

const props = defineProps<{ modelKind: ModelKind; disabled?: boolean }>();
const editor = defineModel<PricingProfileEditorState>({ required: true });
const { t } = useI18n();
const expanded = ref<UsageMeter[]>([]);
const bands = computed(() => [editor.value.base, ...editor.value.tiers]);
const effectiveFromLocal = computed({
  get: () => {
    const timestamp = Date.parse(editor.value.effectiveFromUtc);
    if (!Number.isFinite(timestamp)) return editor.value.effectiveFromUtc;
    const date = new Date(timestamp);
    return new Date(timestamp - date.getTimezoneOffset() * 60_000).toISOString().slice(0, 16);
  },
  set: (value: string) => {
    const timestamp = Date.parse(value);
    editor.value.effectiveFromUtc = Number.isFinite(timestamp)
      ? new Date(timestamp).toISOString()
      : value;
  },
});
const timezones = computed(() => {
  const supported = (Intl as typeof Intl & { supportedValuesOf?: (key: "timeZone") => string[] }).supportedValuesOf?.("timeZone") ?? [];
  return [...new Set([editor.value.timezone, "UTC", ...supported])];
});
const meterLabel = (meter: UsageMeter) => usageMeterLabel(meter, t);
const itemFor = (band: EditablePriceBand, meter: UsageMeter) => band.items.find((item) => item.meter === meter);
const setAmount = (band: EditablePriceBand, meter: UsageMeter, key: "primaryAmount" | "alternateAmount", value: unknown) => {
  const item = itemFor(band, meter); if (item) item[key] = String(value);
};
const removeMeter = (meter: UsageMeter) => {
  for (const band of bands.value) band.items = band.items.filter((item) => item.meter !== meter);
};
const setTrigger = (value: unknown) => {
  for (const band of bands.value) {
    const item = itemFor(band, "request.count");
    if (item) item.chargeTrigger = String(value) as "UPSTREAM_SUCCESS" | "UPSTREAM_DISPATCHED";
  }
};
const toggleExpanded = (meter: UsageMeter) => {
  expanded.value = expanded.value.includes(meter) ? expanded.value.filter((item) => item !== meter) : [...expanded.value, meter];
};
function addWindow(): void {
  if (editor.value.windows.length >= 64) return;
  editor.value.windows.push({ selectorKind: "WEEKDAYS", weekdays: [], start: "09:00", end: "17:00" });
}
function setExplicitDays(index: number, value: string | number): void {
  const window = editor.value.windows[index]; if (!window) return;
  window.weekdays = String(value).split(",").map((day) => Number(day.trim())).filter(Number.isInteger);
}
</script>

<template>
  <section class="space-y-5 border-y border-border bg-background py-5">
    <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
      <div><Label for="rate-card-effective-from">{{ $t("rateCardEditPage.editor.effectiveFrom") }}</Label><Input id="rate-card-effective-from" v-model="effectiveFromLocal" type="datetime-local" step="60" class="mt-1.5" :disabled="disabled" /></div>
      <div><Label for="rate-card-pricing-mode">{{ $t("rateCardEditPage.editor.mode") }}</Label><Select v-model="editor.mode" :disabled="disabled"><SelectTrigger id="rate-card-pricing-mode" class="mt-1.5 w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="STANDARD">{{ $t("rateCardEditPage.editor.standard") }}</SelectItem><SelectItem value="SCHEDULED">{{ $t("rateCardEditPage.editor.scheduled") }}</SelectItem></SelectContent></Select></div>
    </div>

    <div class="flex flex-wrap items-end gap-3 border-t border-border pt-4">
      <div class="mr-auto"><h3 class="text-sm font-semibold">{{ $t("rateCardEditPage.editor.profiles") }}</h3><p class="mt-1 text-xs text-muted-foreground">{{ $t("rateCardEditPage.editor.maxTiers") }}</p></div>
      <div v-for="(tier, index) in editor.tiers" :key="index" class="w-36"><Label :for="`tier-${index}`">{{ $t("rateCardEditPage.editor.tier", { number: index + 1 }) }}</Label><div class="mt-1 flex gap-1"><Input :id="`tier-${index}`" v-model="tier.threshold" inputmode="numeric" /><Button type="button" size="icon-sm" variant="ghost" :aria-label="$t('common.delete')" @click="editor.tiers.splice(index, 1)"><Trash2 /></Button></div></div>
      <Button type="button" size="sm" variant="outline" :disabled="disabled || editor.tiers.length >= 5" @click="addTier(editor)"><Plus class="h-4 w-4" />{{ $t("rateCardEditPage.editor.addTier") }}</Button>
    </div>

    <div class="overflow-hidden border border-border">
      <Table class="min-w-[760px] text-xs">
        <TableHeader><TableRow class="bg-muted/50 hover:bg-muted/50"><TableHead class="min-w-44">{{ $t("rateCardEditPage.editor.meter") }}</TableHead><TableHead v-for="(_band, index) in bands" :key="index">{{ index === 0 ? $t("rateCardEditPage.editor.base") : $t("rateCardEditPage.editor.tier", { number: index }) }}</TableHead><TableHead>{{ $t("rateCardEditPage.editor.trigger") }}</TableHead><TableHead class="w-12"><span class="sr-only">{{ $t("common.actions") }}</span></TableHead></TableRow></TableHeader>
        <TableBody>
          <template v-for="baseItem in editor.base.items" :key="baseItem.meter">
            <TableRow>
              <TableCell><Button v-if="editor.mode === 'SCHEDULED'" type="button" variant="ghost" size="sm" class="mr-1 px-1" @click="toggleExpanded(baseItem.meter)"><ChevronDown v-if="expanded.includes(baseItem.meter)" class="h-3.5 w-3.5" /><ChevronRight v-else class="h-3.5 w-3.5" /></Button><span class="font-medium">{{ meterLabel(baseItem.meter) }}</span><span class="ml-2 text-[10px] text-muted-foreground">/ {{ baseItem.pricingQuantity === '1000000' ? '1M' : '1' }}</span></TableCell>
              <TableCell v-for="(band, index) in bands" :key="index"><div class="relative"><Input :model-value="itemFor(band, baseItem.meter)?.primaryAmount" inputmode="decimal" class="pr-8" :disabled="disabled" @update:model-value="setAmount(band, baseItem.meter, 'primaryAmount', $event)" /><Button type="button" variant="ghost" size="icon-sm" class="absolute right-0 top-0" :aria-label="$t('common.clear')" :disabled="disabled" @click="setAmount(band, baseItem.meter, 'primaryAmount', '')"><X class="h-3.5 w-3.5" /></Button></div></TableCell>
              <TableCell><Select v-if="baseItem.meter === 'request.count'" :model-value="baseItem.chargeTrigger ?? 'UPSTREAM_SUCCESS'" @update:model-value="setTrigger"><SelectTrigger class="w-44"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="UPSTREAM_SUCCESS">{{ $t("rateCardEditPage.editor.triggerSuccess") }}</SelectItem><SelectItem value="UPSTREAM_DISPATCHED">{{ $t("rateCardEditPage.editor.triggerDispatched") }}</SelectItem></SelectContent></Select></TableCell>
              <TableCell><Button type="button" size="icon-sm" variant="ghost" class="text-muted-foreground hover:text-destructive" :aria-label="$t('rateCardEditPage.editor.removeMeter', { meter: meterLabel(baseItem.meter) })" :disabled="editor.base.items.length <= 1" @click="removeMeter(baseItem.meter)"><Trash2 class="h-4 w-4" /></Button></TableCell>
            </TableRow>
            <TableRow v-if="editor.mode === 'SCHEDULED' && expanded.includes(baseItem.meter)" class="bg-muted/30 hover:bg-muted/30">
              <TableCell class="pl-10 text-muted-foreground">{{ $t("rateCardEditPage.editor.alternateAmount") }}</TableCell>
              <TableCell v-for="(band, index) in bands" :key="index"><div class="relative"><Input :model-value="itemFor(band, baseItem.meter)?.alternateAmount" :placeholder="itemFor(band, baseItem.meter)?.primaryAmount" inputmode="decimal" class="pr-8" :disabled="disabled" @update:model-value="setAmount(band, baseItem.meter, 'alternateAmount', $event)" /><Button type="button" variant="ghost" size="icon-sm" class="absolute right-0 top-0" :aria-label="$t('common.clear')" :disabled="disabled" @click="setAmount(band, baseItem.meter, 'alternateAmount', '')"><X class="h-3.5 w-3.5" /></Button></div></TableCell><TableCell /><TableCell />
            </TableRow>
          </template>
        </TableBody>
      </Table>
    </div>

    <div v-if="editor.mode === 'SCHEDULED'" class="space-y-4 border-t border-border pt-5">
      <div class="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between"><div class="w-full sm:max-w-md"><Label for="rate-card-timezone">{{ $t("rateCardEditPage.editor.timezone") }}</Label><Select v-model="editor.timezone"><SelectTrigger id="rate-card-timezone" class="mt-1.5 w-full"><SelectValue /></SelectTrigger><SelectContent class="max-h-80"><SelectItem v-for="zone in timezones" :key="zone" :value="zone">{{ zone }}</SelectItem></SelectContent></Select></div><Button type="button" size="sm" variant="outline" @click="addWindow"><Clock3 class="h-4 w-4" />{{ $t("rateCardEditPage.editor.addWindow") }}</Button></div>
      <div v-for="(window, index) in editor.windows" :key="index" class="grid grid-cols-1 gap-3 border-b border-border pb-4 sm:grid-cols-[1fr_1fr_1fr_auto] sm:items-end">
        <div><Label>{{ $t("rateCardEditPage.editor.days") }}</Label><Select v-model="window.selectorKind"><SelectTrigger class="mt-1.5 w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="EVERY_DAY">{{ $t("rateCardEditPage.editor.everyDay") }}</SelectItem><SelectItem value="WEEKDAYS">{{ $t("rateCardEditPage.editor.weekdays") }}</SelectItem><SelectItem value="WEEKENDS">{{ $t("rateCardEditPage.editor.weekends") }}</SelectItem><SelectItem value="EXPLICIT_DAYS">{{ $t("rateCardEditPage.editor.customDays") }}</SelectItem></SelectContent></Select><Input v-if="window.selectorKind === 'EXPLICIT_DAYS'" class="mt-2" :model-value="window.weekdays.join(',')" :placeholder="$t('rateCardEditPage.editor.explicitDays')" @update:model-value="setExplicitDays(index, $event)" /></div>
        <div><Label>{{ $t("rateCardEditPage.editor.start") }}</Label><Input v-model="window.start" type="time" class="mt-1.5 font-mono" :disabled="disabled" /></div><div><Label>{{ $t("rateCardEditPage.editor.end") }}</Label><Input v-model="window.end" type="time" class="mt-1.5 font-mono" :disabled="disabled" /></div>
        <div class="flex gap-1"><Button type="button" size="icon-sm" variant="outline" :aria-label="$t('rateCardEditPage.editor.splitWindow')" @click="splitCrossMidnightWindow(editor, index)"><Scissors class="h-4 w-4" /></Button><Button type="button" size="icon-sm" variant="ghost" class="text-muted-foreground hover:text-destructive" :aria-label="$t('rateCardEditPage.editor.removeWindow', { index: index + 1 })" @click="editor.windows.splice(index, 1)"><Trash2 class="h-4 w-4" /></Button></div>
      </div>
    </div>
  </section>
</template>
