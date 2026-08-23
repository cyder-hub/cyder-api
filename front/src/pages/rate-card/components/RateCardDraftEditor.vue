<script setup lang="ts">
import { ArrowDown, ArrowUp, CopyPlus, Plus, Scissors, Trash2 } from "lucide-vue-next";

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
  addMeterToBand,
  applicableRateCardMeters,
  cloneNextTier,
  createEmptyBand,
  moveTier,
  splitCrossMidnightWindow,
  type DraftEditorIssue,
  type EditablePriceBand,
  type EditableRateCardDraft,
} from "../composables/rateCardDraftEditor";

const props = defineProps<{
  modelKind: ModelKind;
  issues: DraftEditorIssue[];
  saving: boolean;
  conflict: boolean;
}>();
const model = defineModel<EditableRateCardDraft>({ required: true });
const emit = defineEmits<{
  dirty: [];
  save: [];
  publish: [];
  discard: [];
}>();

const meters = applicableRateCardMeters(props.modelKind);

function touch(): void {
  emit("dirty");
}

function addBase(): void {
  model.value.base = createEmptyBand();
  touch();
}

function addMeter(band: EditablePriceBand, value: unknown): void {
  if (typeof value === "string" && addMeterToBand(band, value as UsageMeter)) touch();
}

function removeMeter(band: EditablePriceBand, index: number): void {
  band.items.splice(index, 1);
  touch();
}

function addTier(): void {
  if (cloneNextTier(model.value)) touch();
}

function reorderTier(index: number, direction: -1 | 1): void {
  if (moveTier(model.value, index, direction)) touch();
}

function removeTier(index: number): void {
  model.value.tiers.splice(index, 1);
  touch();
}

function removeTierMeter(tier: EditablePriceBand, index: number): void {
  tier.items.splice(index, 1);
  touch();
}

function addWindow(): void {
  if (model.value.touWindows.length >= 64) return;
  model.value.touWindows.push({
    weekday: 1,
    start: "09:00",
    end: "17:00",
    multiplier: "1",
  });
  touch();
}

function splitWindow(index: number): void {
  if (splitCrossMidnightWindow(model.value, index)) touch();
}

function removeWindow(index: number): void {
  model.value.touWindows.splice(index, 1);
  touch();
}
</script>

<template>
  <section class="space-y-5 rounded-xl border border-gray-200 bg-white p-4 sm:p-6">
    <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
      <div>
        <h2 class="text-base font-semibold text-gray-900">
          {{ $t("rateCardEditPage.draft.title", { version: model.versionNumber }) }}
        </h2>
        <p class="mt-1 text-sm text-gray-500">
          {{ $t("rateCardEditPage.draft.revision", { revision: model.revision }) }}
        </p>
      </div>
      <div class="flex flex-col gap-2 sm:flex-row">
        <Button variant="outline" :disabled="saving" @click="emit('discard')">
          <Trash2 class="h-4 w-4" />
          {{ $t("rateCardEditPage.draft.discard") }}
        </Button>
        <Button variant="outline" :disabled="saving || conflict" @click="emit('save')">
          {{ $t("rateCardEditPage.draft.save") }}
        </Button>
        <Button :disabled="saving || conflict" @click="emit('publish')">
          {{ $t("rateCardEditPage.draft.publish") }}
        </Button>
      </div>
    </div>

    <div class="rounded-lg border border-gray-200 bg-gray-50 p-3">
      <Label for="draft-effective-utc">{{ $t("rateCardEditPage.draft.effectiveUtc") }}</Label>
      <Input
        id="draft-effective-utc"
        v-model="model.effectiveFromUtc"
        class="mt-1.5 font-mono"
        placeholder="2026-08-25T00:00:00.000Z"
        @update:model-value="touch"
      />
      <p class="mt-1.5 text-xs leading-5 text-gray-500">
        {{ $t("rateCardEditPage.draft.effectiveHint") }}
      </p>
    </div>

    <div class="space-y-3">
      <div class="flex items-center justify-between gap-3">
        <div>
          <h3 class="text-sm font-semibold text-gray-900">{{ $t("rateCardEditPage.draft.base") }}</h3>
          <p class="mt-0.5 text-xs text-gray-500">{{ $t("rateCardEditPage.draft.amountHint") }}</p>
        </div>
        <Button v-if="!model.base" size="sm" variant="outline" @click="addBase">
          <Plus class="h-4 w-4" />
          {{ $t("rateCardEditPage.draft.addBase") }}
        </Button>
      </div>

      <div v-if="model.base" class="rounded-xl border border-gray-200 p-3 sm:p-4">
        <div class="flex flex-col gap-2 sm:flex-row sm:items-end sm:justify-between">
          <div class="w-full sm:max-w-48">
            <Label for="base-threshold">{{ $t("rateCardEditPage.draft.threshold") }}</Label>
            <Input id="base-threshold" model-value="0" class="mt-1.5" disabled />
          </div>
          <Select @update:model-value="addMeter(model.base!, $event)">
            <SelectTrigger class="w-full sm:w-64" :aria-label="$t('rateCardEditPage.draft.addMeter')"><SelectValue :placeholder="$t('rateCardEditPage.draft.addMeter')" /></SelectTrigger>
            <SelectContent>
              <SelectItem
                v-for="meter in meters.filter((meter) => !model.base!.items.some((item) => item.meter === meter))"
                :key="meter"
                :value="meter"
              >
                {{ meter }}
              </SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div class="mt-3 space-y-2">
          <div
            v-for="(item, index) in model.base.items"
            :key="item.meter"
            class="grid grid-cols-1 gap-2 rounded-lg bg-gray-50 p-3 sm:grid-cols-[minmax(0,1.4fr)_minmax(0,1fr)_minmax(0,1fr)_auto] sm:items-end"
          >
            <div>
              <p class="text-sm font-medium text-gray-700">{{ $t("rateCardEditPage.draft.meter") }}</p>
              <p class="mt-2 break-all font-mono text-xs text-gray-700">{{ item.meter }}</p>
            </div>
            <div>
              <Label :for="`base-item-${index}-amount`">{{ $t("rateCardEditPage.draft.amount") }}</Label>
              <Input :id="`base-item-${index}-amount`" v-model="item.amount" class="mt-1.5" inputmode="decimal" @update:model-value="touch" />
            </div>
            <div>
              <Label :for="`base-item-${index}-quantity`">{{ $t("rateCardEditPage.draft.quantity") }}</Label>
              <Input :id="`base-item-${index}-quantity`" v-model="item.pricingQuantity" class="mt-1.5" inputmode="numeric" @update:model-value="touch" />
            </div>
            <div class="flex items-end gap-2">
              <Select v-if="item.meter === 'request.count'" v-model="item.chargeTrigger" @update:model-value="touch">
                <SelectTrigger class="min-w-48" :aria-label="$t('rateCardEditPage.draft.requestTrigger')"><SelectValue /></SelectTrigger>
                <SelectContent>
                  <SelectItem value="UPSTREAM_SUCCESS">{{ $t("rateCardTrigger.UPSTREAM_SUCCESS") }}</SelectItem>
                  <SelectItem value="UPSTREAM_DISPATCHED">{{ $t("rateCardTrigger.UPSTREAM_DISPATCHED") }}</SelectItem>
                </SelectContent>
              </Select>
              <Button variant="ghost" size="icon-sm" :aria-label="$t('rateCardEditPage.draft.removeMeter', { meter: item.meter })" @click="removeMeter(model.base!, index)">
                <Trash2 class="h-4 w-4" />
              </Button>
            </div>
          </div>
          <p v-if="!model.base.items.length" class="rounded-lg border border-dashed border-gray-200 py-6 text-center text-xs text-gray-500">
            {{ $t("rateCardEditPage.draft.noItems") }}
          </p>
        </div>
      </div>
    </div>

    <div class="space-y-3 border-t border-gray-100 pt-5">
      <div class="flex items-center justify-between gap-3">
        <div>
          <h3 class="text-sm font-semibold text-gray-900">{{ $t("rateCardEditPage.draft.tiers") }}</h3>
          <p class="mt-0.5 text-xs text-gray-500">{{ $t("rateCardEditPage.draft.tierHint") }}</p>
        </div>
        <Button size="sm" variant="outline" :disabled="!model.base || model.tiers.length >= 32" @click="addTier">
          <CopyPlus class="h-4 w-4" />
          {{ $t("rateCardEditPage.draft.cloneTier") }}
        </Button>
      </div>
      <article v-for="(tier, tierIndex) in model.tiers" :key="tierIndex" class="rounded-xl border border-gray-200 p-3 sm:p-4">
        <div class="flex flex-col gap-2 sm:flex-row sm:items-end sm:justify-between">
          <div class="w-full sm:max-w-64">
            <Label :for="`tier-${tierIndex}-threshold`">{{ $t("rateCardEditPage.draft.tierThreshold", { index: tierIndex + 1 }) }}</Label>
            <Input :id="`tier-${tierIndex}-threshold`" v-model="tier.threshold" class="mt-1.5" inputmode="numeric" @update:model-value="touch" />
          </div>
          <div class="flex flex-col gap-2 sm:flex-row sm:items-center">
            <Select
              :disabled="tier.items.length >= meters.length"
              @update:model-value="addMeter(tier, $event)"
            >
              <SelectTrigger
                class="w-full sm:w-56"
                :aria-label="$t('rateCardEditPage.draft.addMeter')"
              >
                <SelectValue :placeholder="$t('rateCardEditPage.draft.addMeter')" />
              </SelectTrigger>
              <SelectContent>
                <SelectItem
                  v-for="meter in meters.filter((meter) => !tier.items.some((item) => item.meter === meter))"
                  :key="meter"
                  :value="meter"
                >
                  {{ meter }}
                </SelectItem>
              </SelectContent>
            </Select>
            <div class="flex gap-1">
              <Button variant="ghost" size="icon-sm" :aria-label="$t('rateCardEditPage.draft.moveTierUp', { index: tierIndex + 1 })" :disabled="tierIndex === 0" @click="reorderTier(tierIndex, -1)"><ArrowUp class="h-4 w-4" /></Button>
              <Button variant="ghost" size="icon-sm" :aria-label="$t('rateCardEditPage.draft.moveTierDown', { index: tierIndex + 1 })" :disabled="tierIndex === model.tiers.length - 1" @click="reorderTier(tierIndex, 1)"><ArrowDown class="h-4 w-4" /></Button>
              <Button variant="ghost" size="icon-sm" :aria-label="$t('rateCardEditPage.draft.removeTier', { index: tierIndex + 1 })" @click="removeTier(tierIndex)"><Trash2 class="h-4 w-4" /></Button>
            </div>
          </div>
        </div>
        <div class="mt-3 space-y-2">
          <div v-for="(item, itemIndex) in tier.items" :key="item.meter" class="grid grid-cols-1 gap-2 rounded-lg bg-gray-50 p-3 sm:grid-cols-[minmax(0,1.4fr)_minmax(0,1fr)_minmax(0,2fr)] sm:items-end">
            <p class="break-all font-mono text-xs text-gray-700">{{ item.meter }}</p>
            <div><Label :for="`tier-${tierIndex}-item-${itemIndex}-amount`">{{ $t("rateCardEditPage.draft.amount") }}</Label><Input :id="`tier-${tierIndex}-item-${itemIndex}-amount`" v-model="item.amount" class="mt-1.5" inputmode="decimal" @update:model-value="touch" /></div>
            <div class="flex flex-col gap-2 sm:flex-row sm:items-end">
              <div class="flex-1"><Label :for="`tier-${tierIndex}-item-${itemIndex}-quantity`">{{ $t("rateCardEditPage.draft.quantity") }}</Label><Input :id="`tier-${tierIndex}-item-${itemIndex}-quantity`" v-model="item.pricingQuantity" class="mt-1.5" inputmode="numeric" @update:model-value="touch" /></div>
              <Select v-if="item.meter === 'request.count'" v-model="item.chargeTrigger" @update:model-value="touch">
                <SelectTrigger class="w-full sm:min-w-48" :aria-label="$t('rateCardEditPage.draft.requestTrigger')"><SelectValue /></SelectTrigger>
                <SelectContent>
                  <SelectItem value="UPSTREAM_SUCCESS">{{ $t("rateCardTrigger.UPSTREAM_SUCCESS") }}</SelectItem>
                  <SelectItem value="UPSTREAM_DISPATCHED">{{ $t("rateCardTrigger.UPSTREAM_DISPATCHED") }}</SelectItem>
                </SelectContent>
              </Select>
              <Button variant="ghost" size="icon-sm" :aria-label="$t('rateCardEditPage.draft.removeTierMeter', { meter: item.meter, index: tierIndex + 1 })" @click="removeTierMeter(tier, itemIndex)"><Trash2 class="h-4 w-4" /></Button>
            </div>
          </div>
        </div>
      </article>
    </div>

    <div class="space-y-3 border-t border-gray-100 pt-5">
      <div class="flex items-center justify-between gap-3">
        <div><h3 class="text-sm font-semibold text-gray-900">{{ $t("rateCardEditPage.draft.tou") }}</h3><p class="mt-0.5 text-xs text-gray-500">{{ $t("rateCardEditPage.draft.touHint") }}</p></div>
        <Button size="sm" variant="outline" :disabled="model.touWindows.length >= 64" @click="addWindow"><Plus class="h-4 w-4" />{{ $t("rateCardEditPage.draft.addWindow") }}</Button>
      </div>
      <div v-for="(window, index) in model.touWindows" :key="index" class="grid grid-cols-1 gap-2 rounded-xl border border-gray-200 p-3 sm:grid-cols-5 sm:items-end">
        <div><Label :for="`tou-${index}-weekday`">{{ $t("rateCardEditPage.draft.weekday") }}</Label><Select v-model="window.weekday" @update:model-value="touch"><SelectTrigger :id="`tou-${index}-weekday`" class="mt-1.5 w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="day in 7" :key="day" :value="day">{{ day }}</SelectItem></SelectContent></Select></div>
        <div><Label :for="`tou-${index}-start`">{{ $t("rateCardEditPage.draft.startUtc") }}</Label><Input :id="`tou-${index}-start`" v-model="window.start" class="mt-1.5" placeholder="09:00" @update:model-value="touch" /></div>
        <div><Label :for="`tou-${index}-end`">{{ $t("rateCardEditPage.draft.endUtc") }}</Label><Input :id="`tou-${index}-end`" v-model="window.end" class="mt-1.5" placeholder="17:00" @update:model-value="touch" /></div>
        <div><Label :for="`tou-${index}-multiplier`">{{ $t("rateCardEditPage.draft.multiplier") }}</Label><Input :id="`tou-${index}-multiplier`" v-model="window.multiplier" class="mt-1.5" inputmode="decimal" @update:model-value="touch" /></div>
        <div class="flex gap-1"><Button variant="outline" size="icon-sm" :aria-label="$t('rateCardEditPage.draft.splitWindow')" @click="splitWindow(index)"><Scissors class="h-4 w-4" /></Button><Button variant="ghost" size="icon-sm" :aria-label="$t('rateCardEditPage.draft.removeWindow', { index: index + 1 })" @click="removeWindow(index)"><Trash2 class="h-4 w-4" /></Button></div>
      </div>
    </div>

    <div v-if="issues.length" role="alert" class="rounded-xl border border-red-200 bg-red-50 p-4">
      <p class="text-sm font-semibold text-red-800">{{ $t("rateCardEditPage.draft.validationTitle") }}</p>
      <ul class="mt-2 space-y-1 text-xs text-red-700">
        <li v-for="item in issues" :key="`${item.path}:${item.code}`"><span class="font-mono">{{ item.path }}</span>: {{ $t(`rateCardEditPage.draft.issue.${item.code}`) }}</li>
      </ul>
    </div>
  </section>
</template>
