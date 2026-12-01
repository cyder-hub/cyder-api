<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { computed, ref } from "vue";
import {
  ChevronDown,
  ChevronRight,
  Plus,
  Trash2,
} from "lucide-vue-next";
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
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import type { BillingScene } from "@/services/types";
import {
  addSelector,
  removeSelector,
  selectorOption,
  selectorOptionsForScene,
  type EditablePriceBand,
  type EditablePriceItem,
} from "../composables/pricingProfileEditor";
import type { PricingEditorState } from "../composables/pricingEditor";
import { addPricingTier as addTier } from "../composables/pricingEditor";
import { usePricingQuantityText } from "../composables/pricingQuantity";
import RateCardSchedulePicker from "./RateCardSchedulePicker.vue";
import RateCardSpecPriceEditor from "./RateCardSpecPriceEditor.vue";

const props = defineProps<{
  scene: BillingScene;
  currency: string;
  disabled?: boolean;
}>();
const editor = defineModel<PricingEditorState>({ required: true });
const selectorToAdd = ref("");
const expandedSpec = ref<string[]>([]);
const quantityText = usePricingQuantityText();

function quantityLabel(item: EditablePriceItem): string {
  return quantityText(item.selectorId);
}
const bands = computed(() => [editor.value.base, ...editor.value.tiers]);
const availableSelectors = computed(() =>
  selectorOptionsForScene(props.scene).filter(
    (option) =>
      !editor.value.base.items.some((item) => item.selectorId === option.id),
  ),
);
const effectiveFromLocal = computed({
  get: () => {
    const timestamp = Date.parse(editor.value.effectiveFromUtc);
    if (!Number.isFinite(timestamp)) return editor.value.effectiveFromUtc;
    const date = new Date(timestamp);
    return new Date(timestamp - date.getTimezoneOffset() * 60_000)
      .toISOString()
      .slice(0, 16);
  },
  set: (value: string) => {
    const timestamp = Date.parse(value);
    editor.value.effectiveFromUtc = Number.isFinite(timestamp)
      ? new Date(timestamp).toISOString()
      : value;
  },
});

function itemFor(
  band: EditablePriceBand,
  selectorId: string,
): EditablePriceItem | undefined {
  return band.items.find((item) => item.selectorId === selectorId);
}

function bandLabel(index: number): string {
  return index === 0
    ? "rateCardEditPage.editor.base"
    : "rateCardEditPage.editor.tier";
}

function addSelectedSelector(): void {
  if (selectorToAdd.value && addSelector(editor.value, selectorToAdd.value))
    selectorToAdd.value = "";
}

function removeSharedSelector(selectorId: string): void {
  removeSelector(editor.value, selectorId);
  expandedSpec.value = expandedSpec.value.filter(
    (value) => value !== selectorId,
  );
}

function removeTier(index: number): void {
  editor.value.tiers.splice(index, 1);
  if (!editor.value.tiers.length) editor.value.tierMode = "NONE";
}

function setFlatAmount(
  band: EditablePriceBand,
  selectorId: string,
  field: "flatPrimaryAmount" | "flatAlternateAmount",
  value: unknown,
): void {
  const item = itemFor(band, selectorId);
  if (item) item[field] = String(value);
}

function setSharedMode(selectorId: string, value: unknown): void {
  const mode = String(value) as EditablePriceItem["mode"];
  for (const band of bands.value) {
    const item = itemFor(band, selectorId);
    if (item) item.mode = mode;
  }
  if (mode === "SPEC_TABLE" && !expandedSpec.value.includes(selectorId))
    expandedSpec.value.push(selectorId);
}

function setSharedTrigger(selectorId: string, value: unknown): void {
  for (const band of bands.value) {
    const item = itemFor(band, selectorId);
    if (item)
      item.chargeTrigger = String(
        value,
      ) as EditablePriceItem["chargeTrigger"];
  }
}

function toggled(list: string[], selectorId: string): string[] {
  return list.includes(selectorId)
    ? list.filter((value) => value !== selectorId)
    : [...list, selectorId];
}

function toggleSpec(selectorId: string): void {
  expandedSpec.value = toggled(expandedSpec.value, selectorId);
}

</script>

<template>
  <section
    data-rate-card-editor
    class="space-y-5 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5"
  >
    <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
      <div>
        <Label for="rate-card-effective-from" class="text-gray-700">
          {{ $t("rateCardEditPage.editor.effectiveFrom") }}
        </Label>
        <Input
          id="rate-card-effective-from"
          v-model="effectiveFromLocal"
          type="datetime-local"
          step="60"
          class="mt-1.5 font-mono text-sm"
          :disabled="disabled"
        />
      </div>
      <div>
        <Label for="rate-card-pricing-mode" class="text-gray-700">
          {{ $t("rateCardEditPage.editor.mode") }}
        </Label>
        <Select v-model="editor.mode" :disabled="disabled">
          <SelectTrigger id="rate-card-pricing-mode" class="mt-1.5 w-full">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="STANDARD">
              {{ $t("rateCardEditPage.editor.standard") }}
            </SelectItem>
            <SelectItem value="SCHEDULED">
              {{ $t("rateCardEditPage.editor.scheduled") }}
            </SelectItem>
          </SelectContent>
        </Select>
      </div>
    </div>

    <p class="rounded-lg border border-gray-200/70 bg-gray-50/80 px-3 py-2 text-xs text-gray-600">
      {{ $t("rateCard.currencyAlways", { currency }) }}
    </p>

    <div class="space-y-4 border-t border-gray-100 pt-5">
      <div class="flex flex-col gap-3 lg:flex-row lg:items-end">
        <div class="mr-auto flex items-center gap-1.5">
          <h3 class="text-sm font-semibold text-gray-900">
            {{ $t("rateCard.selectorTitle") }}
          </h3>
          <HelpHint :label="$t('common.details')" :content="$t('rateCard.matrixHint')" />
        </div>
        <div class="flex w-full gap-2 sm:w-auto">
          <Select
            v-model="selectorToAdd"
            :disabled="disabled || !availableSelectors.length"
          >
            <SelectTrigger class="min-w-0 flex-1 sm:w-60">
              <SelectValue :placeholder="$t('rateCard.addSelector')" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem
                v-for="option in availableSelectors"
                :key="option.id"
                :value="option.id"
              >
                {{ $t(`rateCard.selectors.${option.id}`) }}
              </SelectItem>
            </SelectContent>
          </Select>
          <Button
            type="button"
            variant="outline"
            :disabled="disabled || !selectorToAdd"
            @click="addSelectedSelector"
          >
            <Plus class="h-4 w-4" />
            {{ $t("common.add") }}
          </Button>
        </div>
        <Button
          type="button"
          variant="outline"
          :disabled="disabled || editor.tiers.length >= 32"
          @click="addTier(editor)"
        >
          <Plus class="h-4 w-4" />
          {{ $t("rateCardEditPage.editor.addTier") }}
        </Button>
      </div>

      <div v-if="editor.tiers.length" class="lg:max-w-lg">
        <div class="flex items-center gap-1.5">
          <Label for="rate-card-tier-basis" class="text-gray-700">
            {{ $t("rateCard.tierBasis") }}
          </Label>
          <HelpHint :label="$t('common.details')" :content="$t('rateCard.tierBasisAllInputHint')" />
        </div>
        <Input
          id="rate-card-tier-basis"
          :model-value="$t('rateCard.tierBasisAllInput')"
          class="mt-1.5 bg-gray-50/70"
          readonly
        />
      </div>

      <div
        v-if="editor.tiers.length"
        class="grid grid-cols-1 gap-3 rounded-xl border border-gray-200/80 bg-gray-50/50 p-3 sm:grid-cols-2 lg:hidden"
      >
        <div
          v-for="(tier, index) in editor.tiers"
          :key="index"
          class="flex items-end gap-2"
        >
          <div class="min-w-0 flex-1">
            <Label :for="`mobile-tier-threshold-${index}`">
              {{ $t("rateCardEditPage.editor.tier", { number: index + 1 }) }}
            </Label>
            <Input
              :id="`mobile-tier-threshold-${index}`"
              v-model="tier.threshold"
              inputmode="numeric"
              class="mt-1.5 bg-white font-mono"
              :disabled="disabled"
            />
          </div>
          <Button
            type="button"
            size="icon-sm"
            variant="ghost"
            class="text-gray-400 hover:text-red-600"
            :aria-label="$t('common.delete')"
            :disabled="disabled"
            @click="removeTier(index)"
          >
            <Trash2 />
          </Button>
        </div>
      </div>
    </div>

    <div
      data-rate-card-matrix
      class="hidden overflow-hidden rounded-xl border border-gray-200/80 lg:block"
    >
      <Table class="text-xs">
        <TableHeader>
          <TableRow class="border-b border-gray-200/80 bg-gray-50/80 hover:bg-gray-50/80">
            <TableHead class="min-w-56 text-[11px] font-medium uppercase tracking-wider text-gray-500">
              {{ $t("rateCardEditPage.editor.meter") }}
            </TableHead>
            <TableHead
              v-for="(band, bandIndex) in bands"
              :key="bandIndex"
              class="min-w-48 align-top"
            >
              <div class="py-2">
                <p class="text-[11px] font-medium uppercase tracking-wider text-gray-500">
                  {{
                    bandIndex === 0
                      ? $t(bandLabel(bandIndex))
                      : $t(bandLabel(bandIndex), { number: bandIndex })
                  }}
                </p>
                <div v-if="bandIndex > 0" class="mt-2 flex gap-1">
                  <Input
                    v-model="band.threshold"
                    inputmode="numeric"
                    class="h-8 bg-white font-mono text-xs"
                    :aria-label="$t('rateCard.minimumBasis')"
                    :disabled="disabled"
                  />
                  <Button
                    type="button"
                    size="icon-sm"
                    variant="ghost"
                    class="h-8 w-8 text-gray-400 hover:text-red-600"
                    :aria-label="$t('common.delete')"
                    :disabled="disabled"
                    @click="removeTier(bandIndex - 1)"
                  >
                    <Trash2 />
                  </Button>
                </div>
              </div>
            </TableHead>
            <TableHead class="min-w-64 align-top text-[11px] font-medium uppercase tracking-wider text-gray-500">
              <span class="block py-2">{{ $t("rateCard.otherSettings") }}</span>
            </TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          <template
            v-for="baseItem in editor.base.items"
            :key="baseItem.selectorId"
          >
            <TableRow class="border-b border-gray-100">
              <TableCell class="whitespace-normal align-top">
                <div class="pt-1.5">
                  <p class="font-medium text-gray-900">
                    {{ $t(`rateCard.selectors.${baseItem.selectorId}`) }}
                  </p>
                  <p class="mt-0.5 text-[11px] text-gray-500">
                    {{ quantityLabel(baseItem) }}
                  </p>
                </div>
              </TableCell>
              <TableCell
                v-for="(band, bandIndex) in bands"
                :key="bandIndex"
                class="align-top"
              >
                <Input
                  v-if="baseItem.mode === 'FLAT'"
                  :model-value="
                    itemFor(band, baseItem.selectorId)?.flatPrimaryAmount
                  "
                  inputmode="decimal"
                  class="font-mono text-xs"
                  :aria-label="
                    $t('rateCard.amountForBand', {
                      band:
                        bandIndex === 0
                          ? $t(bandLabel(bandIndex))
                          : $t(bandLabel(bandIndex), { number: bandIndex }),
                      currency,
                    })
                  "
                  :disabled="disabled"
                  @update:model-value="
                    setFlatAmount(
                      band,
                      baseItem.selectorId,
                      'flatPrimaryAmount',
                      $event,
                    )
                  "
                />
                <Button
                  v-else
                  type="button"
                  size="sm"
                  variant="outline"
                  class="w-full justify-start"
                  @click="toggleSpec(baseItem.selectorId)"
                >
                  {{
                    $t("rateCard.specRowCount", {
                      count:
                        itemFor(band, baseItem.selectorId)?.specRows.length ?? 0,
                    })
                  }}
                </Button>
              </TableCell>
              <TableCell class="whitespace-normal align-top">
                <div class="flex items-start justify-between gap-2">
                  <div class="min-w-0 flex-1 space-y-2">
                    <div
                      v-if="selectorOption(baseItem.selectorId)?.specTableAllowed"
                    >
                      <span class="mb-1 block text-[11px] text-gray-500">
                        {{ $t("rateCard.unitMode") }}
                      </span>
                      <Select
                        :model-value="baseItem.mode"
                        :disabled="disabled"
                        @update:model-value="
                          setSharedMode(baseItem.selectorId, $event)
                        "
                      >
                        <SelectTrigger class="w-full"><SelectValue /></SelectTrigger>
                        <SelectContent>
                          <SelectItem value="FLAT">
                            {{ $t("rateCard.flat") }}
                          </SelectItem>
                          <SelectItem value="SPEC_TABLE">
                            {{ $t("rateCard.specTable") }}
                          </SelectItem>
                        </SelectContent>
                      </Select>
                    </div>
                    <div v-if="baseItem.selectorId === 'request'">
                      <span class="mb-1 block text-[11px] text-gray-500">
                        {{ $t("rateCardEditPage.editor.trigger") }}
                      </span>
                      <Select
                        :model-value="baseItem.chargeTrigger ?? 'UPSTREAM_SUCCESS'"
                        :disabled="disabled"
                        @update:model-value="
                          setSharedTrigger(baseItem.selectorId, $event)
                        "
                      >
                        <SelectTrigger class="w-full"><SelectValue /></SelectTrigger>
                        <SelectContent>
                          <SelectItem value="UPSTREAM_SUCCESS">
                            {{ $t("rateCardEditPage.editor.triggerSuccess") }}
                          </SelectItem>
                          <SelectItem value="UPSTREAM_DISPATCHED">
                            {{ $t("rateCardEditPage.editor.triggerDispatched") }}
                          </SelectItem>
                        </SelectContent>
                      </Select>
                    </div>
                    <Button
                      v-if="baseItem.mode === 'SPEC_TABLE'"
                      type="button"
                      size="sm"
                      variant="outline"
                      @click="toggleSpec(baseItem.selectorId)"
                    >
                      <ChevronDown
                        v-if="expandedSpec.includes(baseItem.selectorId)"
                        class="h-4 w-4"
                      />
                      <ChevronRight v-else class="h-4 w-4" />
                      {{ $t("rateCard.editSpecifications") }}
                    </Button>
                  </div>
                  <Button
                    type="button"
                    size="icon-sm"
                    variant="ghost"
                    class="shrink-0 text-gray-400 hover:text-red-600"
                    :aria-label="
                      $t('rateCardEditPage.editor.removeMeter', {
                        meter: $t(
                          `rateCard.selectors.${baseItem.selectorId}`,
                        ),
                      })
                    "
                    :disabled="disabled || editor.base.items.length <= 1"
                    @click="removeSharedSelector(baseItem.selectorId)"
                  >
                    <Trash2 />
                  </Button>
                </div>
              </TableCell>
            </TableRow>

            <TableRow
              v-if="editor.mode === 'SCHEDULED' && baseItem.mode === 'FLAT'"
              class="bg-gray-50/60 hover:bg-gray-50/60"
            >
              <TableCell class="pl-10 text-gray-500">
                {{ $t("rateCardEditPage.editor.alternateAmount") }}
              </TableCell>
              <TableCell
                v-for="(band, bandIndex) in bands"
                :key="bandIndex"
              >
                <Input
                  :model-value="
                    itemFor(band, baseItem.selectorId)?.flatAlternateAmount
                  "
                  :placeholder="
                    itemFor(band, baseItem.selectorId)?.flatPrimaryAmount
                  "
                  inputmode="decimal"
                  :aria-label="$t('rateCard.alternateAmount', { currency })"
                  :disabled="disabled"
                  @update:model-value="
                    setFlatAmount(
                      band,
                      baseItem.selectorId,
                      'flatAlternateAmount',
                      $event,
                    )
                  "
                />
              </TableCell>
              <TableCell />
            </TableRow>

            <TableRow
              v-if="
                baseItem.mode === 'SPEC_TABLE' &&
                expandedSpec.includes(baseItem.selectorId)
              "
              class="bg-gray-50/40 hover:bg-gray-50/40"
            >
              <TableCell :colspan="bands.length + 2" class="p-4">
                <RateCardSpecPriceEditor
                  :state="editor"
                  :selector-id="baseItem.selectorId"
                  :currency="currency"
                  :disabled="disabled"
                />
              </TableCell>
            </TableRow>
          </template>
        </TableBody>
      </Table>
    </div>

    <div
      data-rate-card-mobile-matrix
      class="divide-y divide-gray-100 rounded-lg border border-gray-200 lg:hidden"
    >
      <section
        v-for="baseItem in editor.base.items"
        :key="baseItem.selectorId"
        class="space-y-4 p-3 sm:p-4"
      >
        <div class="flex items-start justify-between gap-3">
          <div>
            <p class="text-sm font-medium text-gray-900">
              {{ $t(`rateCard.selectors.${baseItem.selectorId}`) }}
            </p>
            <p class="mt-1 text-xs text-gray-500">
              {{ quantityLabel(baseItem) }}
            </p>
          </div>
          <div class="flex gap-1">
            <Button
              type="button"
              size="icon-sm"
              variant="ghost"
              class="text-gray-400 hover:text-red-600"
              :aria-label="$t('common.delete')"
              :disabled="disabled || editor.base.items.length <= 1"
              @click="removeSharedSelector(baseItem.selectorId)"
            >
              <Trash2 />
            </Button>
          </div>
        </div>

        <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div v-if="selectorOption(baseItem.selectorId)?.specTableAllowed">
            <Label>{{ $t("rateCard.unitMode") }}</Label>
            <Select
              :model-value="baseItem.mode"
              :disabled="disabled"
              @update:model-value="setSharedMode(baseItem.selectorId, $event)"
            >
              <SelectTrigger class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="FLAT">{{ $t("rateCard.flat") }}</SelectItem>
                <SelectItem value="SPEC_TABLE">
                  {{ $t("rateCard.specTable") }}
                </SelectItem>
              </SelectContent>
            </Select>
          </div>
          <div v-if="baseItem.selectorId === 'request'" class="sm:col-span-2">
            <Label>{{ $t("rateCardEditPage.editor.trigger") }}</Label>
            <Select
              :model-value="baseItem.chargeTrigger ?? 'UPSTREAM_SUCCESS'"
              :disabled="disabled"
              @update:model-value="setSharedTrigger(baseItem.selectorId, $event)"
            >
              <SelectTrigger class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="UPSTREAM_SUCCESS">
                  {{ $t("rateCardEditPage.editor.triggerSuccess") }}
                </SelectItem>
                <SelectItem value="UPSTREAM_DISPATCHED">
                  {{ $t("rateCardEditPage.editor.triggerDispatched") }}
                </SelectItem>
              </SelectContent>
            </Select>
          </div>
        </div>

        <div
          v-if="baseItem.mode === 'FLAT'"
          class="grid grid-cols-1 gap-3 sm:grid-cols-2"
        >
          <div v-for="(band, bandIndex) in bands" :key="bandIndex">
            <Label>
              {{
                bandIndex === 0
                  ? $t(bandLabel(bandIndex))
                  : $t(bandLabel(bandIndex), { number: bandIndex })
              }}
            </Label>
            <Input
              :model-value="
                itemFor(band, baseItem.selectorId)?.flatPrimaryAmount
              "
              inputmode="decimal"
              class="mt-1.5"
              :disabled="disabled"
              @update:model-value="
                setFlatAmount(
                  band,
                  baseItem.selectorId,
                  'flatPrimaryAmount',
                  $event,
                )
              "
            />
            <template v-if="editor.mode === 'SCHEDULED'">
              <Label class="mt-2">
                {{ $t("rateCardEditPage.editor.alternateAmount") }}
              </Label>
              <Input
                :model-value="
                  itemFor(band, baseItem.selectorId)?.flatAlternateAmount
                "
                :placeholder="
                  itemFor(band, baseItem.selectorId)?.flatPrimaryAmount
                "
                inputmode="decimal"
                class="mt-1.5"
                :disabled="disabled"
                @update:model-value="
                  setFlatAmount(
                    band,
                    baseItem.selectorId,
                    'flatAlternateAmount',
                    $event,
                  )
                "
              />
            </template>
          </div>
        </div>

        <template v-else>
          <Button
            type="button"
            size="sm"
            variant="outline"
            @click="toggleSpec(baseItem.selectorId)"
          >
            <ChevronDown
              v-if="expandedSpec.includes(baseItem.selectorId)"
              class="h-4 w-4"
            />
            <ChevronRight v-else class="h-4 w-4" />
            {{ $t("rateCard.editSpecifications") }}
          </Button>
          <RateCardSpecPriceEditor
            v-if="expandedSpec.includes(baseItem.selectorId)"
            :state="editor"
            :selector-id="baseItem.selectorId"
            :currency="currency"
            :disabled="disabled"
          />
        </template>
      </section>
    </div>

    <div v-if="editor.mode === 'SCHEDULED'" class="space-y-3 border-t border-gray-100 pt-5">
      <RateCardSchedulePicker v-model="editor.scheduleId" :disabled="disabled" />
      <p v-if="editor.scheduleId === null" class="text-sm text-amber-800">{{ $t("rateCardSchedule.scheduleRequired") }}</p>
    </div>
  </section>
</template>
