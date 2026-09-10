<script setup lang="ts">
import { computed } from "vue";
import { Clock3, Plus, Scissors, Trash2 } from "lucide-vue-next";

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { ModelKind, UsageMeter } from "@/services/types";
import {
  addMeter,
  addTier,
  applicableRateCardMeters,
  splitCrossMidnightWindow,
  type EditablePriceBand,
  type PricingProfileEditorState,
} from "../composables/pricingProfileEditor";

const props = defineProps<{ modelKind: ModelKind; disabled?: boolean }>();
const editor = defineModel<PricingProfileEditorState>({ required: true });

const applicableMeters = computed(() => applicableRateCardMeters(props.modelKind));

function addMissingMeter(band: EditablePriceBand): void {
  const meter = applicableMeters.value.find(
    (candidate) => !band.items.some((item) => item.meter === candidate),
  );
  if (meter) addMeter(band, meter);
}

function removeItem(band: EditablePriceBand, index: number): void {
  band.items.splice(index, 1);
}

function setMeter(band: EditablePriceBand, index: number, value: unknown): void {
  const item = band.items[index];
  if (!item) return;
  item.meter = String(value) as UsageMeter;
  item.chargeTrigger = item.meter === "request.count" ? "UPSTREAM_SUCCESS" : null;
}

function addWindow(): void {
  if (editor.value.windows.length >= 64) return;
  editor.value.windows.push({
    selectorKind: "WEEKDAYS",
    weekdays: [],
    start: "09:00",
    end: "17:00",
  });
}

function setExplicitDays(index: number, value: string | number): void {
  const window = editor.value.windows[index];
  if (!window) return;
  window.weekdays = String(value)
    .split(",")
    .map((day) => Number(day.trim()))
    .filter((day) => Number.isInteger(day));
}
</script>

<template>
  <section class="space-y-5 rounded-xl border border-gray-200 bg-white p-4 sm:p-6">
    <div>
      <h2 class="text-base font-semibold text-gray-900">{{ $t("rateCardEditPage.editor.title") }}</h2>
      <p class="mt-1 text-sm leading-6 text-gray-500">{{ $t("rateCardEditPage.editor.hint") }}</p>
    </div>

    <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
      <div>
        <Label for="rate-card-effective-from">{{ $t("rateCardEditPage.editor.effectiveFrom") }}</Label>
        <Input id="rate-card-effective-from" v-model="editor.effectiveFromUtc" class="mt-1.5 font-mono" :disabled="disabled" />
        <p class="mt-1 text-xs text-gray-500">{{ $t("rateCardEditPage.editor.utcHint") }}</p>
      </div>
      <div>
        <Label for="rate-card-pricing-mode">{{ $t("rateCardEditPage.editor.mode") }}</Label>
        <Select v-model="editor.mode" :disabled="disabled">
          <SelectTrigger id="rate-card-pricing-mode" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="STANDARD">{{ $t("rateCardEditPage.editor.standard") }}</SelectItem>
            <SelectItem value="SCHEDULED">{{ $t("rateCardEditPage.editor.scheduled") }}</SelectItem>
          </SelectContent>
        </Select>
      </div>
    </div>

    <div class="space-y-4 border-t border-gray-100 pt-5">
      <div class="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
        <div>
          <h3 class="text-sm font-semibold text-gray-900">{{ $t("rateCardEditPage.editor.profiles") }}</h3>
          <p class="mt-1 text-xs text-gray-500">{{ $t("rateCardEditPage.editor.profileShapeHint") }}</p>
        </div>
        <Button type="button" size="sm" variant="outline" :disabled="disabled || editor.tiers.length >= 32" @click="addTier(editor)">
          <Plus class="h-4 w-4" />{{ $t("rateCardEditPage.editor.addTier") }}
        </Button>
      </div>

      <div
        v-for="(band, bandIndex) in [editor.base, ...editor.tiers]"
        :key="bandIndex"
        class="space-y-3 border-b border-gray-100 pb-4 last:border-b-0"
      >
        <div class="flex flex-col gap-2 sm:flex-row sm:items-end sm:justify-between">
          <div class="w-full sm:max-w-xs">
            <Label :for="`rate-card-threshold-${bandIndex}`">{{ bandIndex === 0 ? $t("rateCardEditPage.editor.base") : $t("rateCardEditPage.editor.tier", { number: bandIndex }) }}</Label>
            <Input :id="`rate-card-threshold-${bandIndex}`" v-model="band.threshold" class="mt-1.5 font-mono" inputmode="numeric" :disabled="disabled || bandIndex === 0" />
          </div>
          <div class="flex gap-2">
            <Button type="button" size="sm" variant="outline" :disabled="disabled || band.items.length >= applicableMeters.length" @click="addMissingMeter(band)">
              <Plus class="h-4 w-4" />{{ $t("rateCardEditPage.editor.addMeter") }}
            </Button>
            <Button v-if="bandIndex > 0" type="button" size="sm" variant="ghost" class="text-gray-500 hover:text-red-600" :disabled="disabled" @click="editor.tiers.splice(bandIndex - 1, 1)">
              <Trash2 class="h-4 w-4" />{{ $t("common.delete") }}
            </Button>
          </div>
        </div>

        <div class="app-scroll-x">
          <table class="w-full min-w-[760px] text-left text-xs">
            <thead class="bg-gray-50/80 text-gray-500">
              <tr>
                <th class="px-3 py-2">{{ $t("rateCardEditPage.editor.meter") }}</th>
                <th class="px-3 py-2">{{ $t("rateCardEditPage.editor.primaryAmount") }}</th>
                <th v-if="editor.mode === 'SCHEDULED'" class="px-3 py-2">{{ $t("rateCardEditPage.editor.alternateAmount") }}</th>
                <th class="px-3 py-2">{{ $t("rateCardEditPage.editor.quantity") }}</th>
                <th class="px-3 py-2">{{ $t("rateCardEditPage.editor.trigger") }}</th>
                <th class="w-12"><span class="sr-only">{{ $t("common.actions") }}</span></th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="(item, itemIndex) in band.items" :key="`${item.meter}-${itemIndex}`" class="border-t border-gray-100">
                <td class="px-3 py-2">
                  <Select :model-value="item.meter" :disabled="disabled" @update:model-value="setMeter(band, itemIndex, $event)">
                    <SelectTrigger class="w-full"><SelectValue /></SelectTrigger>
                    <SelectContent><SelectItem v-for="meter in applicableMeters" :key="meter" :value="meter">{{ meter }}</SelectItem></SelectContent>
                  </Select>
                </td>
                <td class="px-3 py-2"><Input v-model="item.primaryAmount" inputmode="decimal" :disabled="disabled" /></td>
                <td v-if="editor.mode === 'SCHEDULED'" class="px-3 py-2"><Input v-model="item.alternateAmount" inputmode="decimal" :disabled="disabled" /></td>
                <td class="px-3 py-2"><Input v-model="item.pricingQuantity" inputmode="numeric" :disabled="disabled" /></td>
                <td class="px-3 py-2">
                  <Select v-if="item.meter === 'request.count'" v-model="item.chargeTrigger" :disabled="disabled">
                    <SelectTrigger class="w-full"><SelectValue /></SelectTrigger>
                    <SelectContent><SelectItem value="UPSTREAM_SUCCESS">UPSTREAM_SUCCESS</SelectItem><SelectItem value="UPSTREAM_DISPATCHED">UPSTREAM_DISPATCHED</SelectItem></SelectContent>
                  </Select>
                  <span v-else class="text-gray-400">—</span>
                </td>
                <td class="px-2 py-2"><Button type="button" size="icon-sm" variant="ghost" class="text-gray-400 hover:text-red-600" :aria-label="$t('rateCardEditPage.editor.removeMeter', { meter: item.meter })" :disabled="disabled" @click="removeItem(band, itemIndex)"><Trash2 class="h-4 w-4" /></Button></td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </div>

    <div v-if="editor.mode === 'SCHEDULED'" class="space-y-4 border-t border-gray-100 pt-5">
      <div class="flex flex-col gap-2 sm:flex-row sm:items-end sm:justify-between">
        <div class="w-full sm:max-w-sm">
          <Label for="rate-card-timezone">{{ $t("rateCardEditPage.editor.timezone") }}</Label>
          <Input id="rate-card-timezone" v-model="editor.timezone" class="mt-1.5 font-mono" :disabled="disabled" />
        </div>
        <Button type="button" size="sm" variant="outline" :disabled="disabled || editor.windows.length >= 64" @click="addWindow">
          <Clock3 class="h-4 w-4" />{{ $t("rateCardEditPage.editor.addWindow") }}
        </Button>
      </div>
      <div v-for="(window, index) in editor.windows" :key="index" class="grid grid-cols-1 gap-3 border-b border-gray-100 pb-4 sm:grid-cols-[1fr_1fr_1fr_auto] sm:items-end">
        <div>
          <Label :for="`schedule-selector-${index}`">{{ $t("rateCardEditPage.editor.days") }}</Label>
          <Select v-model="window.selectorKind" :disabled="disabled">
            <SelectTrigger :id="`schedule-selector-${index}`" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
            <SelectContent><SelectItem value="EVERY_DAY">EVERY_DAY</SelectItem><SelectItem value="WEEKDAYS">WEEKDAYS</SelectItem><SelectItem value="WEEKENDS">WEEKENDS</SelectItem><SelectItem value="EXPLICIT_DAYS">EXPLICIT_DAYS</SelectItem></SelectContent>
          </Select>
          <Input v-if="window.selectorKind === 'EXPLICIT_DAYS'" class="mt-2" :model-value="window.weekdays.join(',')" :placeholder="$t('rateCardEditPage.editor.explicitDays')" :disabled="disabled" @update:model-value="setExplicitDays(index, $event)" />
        </div>
        <div><Label :for="`schedule-start-${index}`">{{ $t("rateCardEditPage.editor.start") }}</Label><Input :id="`schedule-start-${index}`" v-model="window.start" class="mt-1.5 font-mono" :disabled="disabled" /></div>
        <div><Label :for="`schedule-end-${index}`">{{ $t("rateCardEditPage.editor.end") }}</Label><Input :id="`schedule-end-${index}`" v-model="window.end" class="mt-1.5 font-mono" :disabled="disabled" /></div>
        <div class="flex gap-1">
          <Button type="button" size="icon-sm" variant="outline" :aria-label="$t('rateCardEditPage.editor.splitWindow')" :disabled="disabled" @click="splitCrossMidnightWindow(editor, index)"><Scissors class="h-4 w-4" /></Button>
          <Button type="button" size="icon-sm" variant="ghost" class="text-gray-400 hover:text-red-600" :aria-label="$t('rateCardEditPage.editor.removeWindow', { index: index + 1 })" :disabled="disabled" @click="editor.windows.splice(index, 1)"><Trash2 class="h-4 w-4" /></Button>
        </div>
      </div>
    </div>
  </section>
</template>
