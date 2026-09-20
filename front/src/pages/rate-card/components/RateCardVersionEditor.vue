<script setup lang="ts">
import { computed, ref } from "vue";
import {
  ChevronDown,
  ChevronRight,
  Clock3,
  Plus,
  Scissors,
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
  addTier,
  isTotalInputTokensTierBasis,
  removeSelector,
  selectorOption,
  selectorOptionsForScene,
  splitCrossMidnightWindow,
  type EditablePriceBand,
  type EditablePriceItem,
  type PricingProfileEditorState,
} from "../composables/pricingProfileEditor";
import RateCardSpecPriceEditor from "./RateCardSpecPriceEditor.vue";

const props = defineProps<{
  scene: BillingScene;
  currency: string;
  disabled?: boolean;
}>();
const editor = defineModel<PricingProfileEditorState>({ required: true });
const selectorToAdd = ref("");
const expandedAlternate = ref<string[]>([]);
const expandedSpec = ref<string[]>([]);
const bands = computed(() => [editor.value.base, ...editor.value.tiers]);
const availableSelectors = computed(() =>
  selectorOptionsForScene(props.scene).filter(
    (option) =>
      !editor.value.base.items.some((item) => item.selectorId === option.id),
  ),
);
const tierBasisIsCanonical = computed(() =>
  isTotalInputTokensTierBasis(editor.value.tierBasis),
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
const timezones = computed(() => {
  const supported =
    (
      Intl as typeof Intl & {
        supportedValuesOf?: (key: "timeZone") => string[];
      }
    ).supportedValuesOf?.("timeZone") ?? [];
  return [...new Set([editor.value.timezone, "UTC", ...supported])];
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
  expandedAlternate.value = expandedAlternate.value.filter(
    (value) => value !== selectorId,
  );
  expandedSpec.value = expandedSpec.value.filter(
    (value) => value !== selectorId,
  );
}

function removeTier(index: number): void {
  editor.value.tiers.splice(index, 1);
  if (!editor.value.tiers.length) editor.value.tierBasis = null;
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

function setSharedQuantity(selectorId: string, value: unknown): void {
  for (const band of bands.value) {
    const item = itemFor(band, selectorId);
    if (item) item.pricingQuantity = String(value);
  }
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

function toggleAlternate(selectorId: string): void {
  expandedAlternate.value = toggled(expandedAlternate.value, selectorId);
}

function toggleSpec(selectorId: string): void {
  expandedSpec.value = toggled(expandedSpec.value, selectorId);
}

function addWindow(): void {
  if (editor.value.windows.length < 64)
    editor.value.windows.push({
      selectorKind: "WEEKDAYS",
      weekdays: [],
      start: "09:00",
      end: "17:00",
    });
}

function setExplicitDays(index: number, value: unknown): void {
  const window = editor.value.windows[index];
  if (window)
    window.weekdays = String(value)
      .split(",")
      .map((day) => Number(day.trim()))
      .filter(Number.isInteger);
}
</script>

<template>
  <section
    data-rate-card-editor
    class="space-y-6 rounded-xl border border-gray-200 bg-white p-4 sm:p-5"
  >
    <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
      <div>
        <Label for="rate-card-effective-from">
          {{ $t("rateCardEditPage.editor.effectiveFrom") }}
        </Label>
        <Input
          id="rate-card-effective-from"
          v-model="effectiveFromLocal"
          type="datetime-local"
          step="60"
          class="mt-1.5"
          :disabled="disabled"
        />
      </div>
      <div>
        <Label for="rate-card-pricing-mode">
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

    <p class="rounded-lg bg-gray-50 px-3 py-2 text-xs text-gray-600">
      {{ $t("rateCardV2.currencyAlways", { currency }) }}
    </p>

    <div class="space-y-4 border-t border-gray-100 pt-5">
      <div class="flex flex-col gap-3 lg:flex-row lg:items-end">
        <div class="mr-auto">
          <h3 class="text-sm font-semibold text-gray-900">
            {{ $t("rateCardV2.selectorTitle") }}
          </h3>
          <p class="mt-1 text-xs text-gray-500">
            {{ $t("rateCardV2.matrixHint") }}
          </p>
        </div>
        <div class="flex w-full gap-2 sm:w-auto">
          <Select
            v-model="selectorToAdd"
            :disabled="disabled || !availableSelectors.length"
          >
            <SelectTrigger class="min-w-0 flex-1 sm:w-64">
              <SelectValue :placeholder="$t('rateCardV2.addSelector')" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem
                v-for="option in availableSelectors"
                :key="option.id"
                :value="option.id"
              >
                {{ $t(`rateCardV2.selectors.${option.id}`) }}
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
        <Label for="rate-card-tier-basis">
          {{ $t("rateCardV2.tierBasis") }}
        </Label>
        <Input
          id="rate-card-tier-basis"
          :model-value="
            tierBasisIsCanonical
              ? $t('rateCardV2.tierBasisAllInput')
              : $t('rateCardV2.tierBasisLegacy')
          "
          class="mt-1.5"
          readonly
        />
        <p class="mt-1.5 text-xs text-gray-500">
          {{
            tierBasisIsCanonical
              ? $t("rateCardV2.tierBasisAllInputHint")
              : $t("rateCardV2.tierBasisLegacyHint")
          }}
        </p>
      </div>

      <div
        v-if="editor.tiers.length"
        class="grid grid-cols-1 gap-3 rounded-lg border border-gray-200 p-3 sm:grid-cols-2 lg:hidden"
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
              class="mt-1.5"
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
      class="hidden overflow-hidden rounded-lg border border-gray-200 lg:block"
    >
      <Table class="text-xs">
        <TableHeader>
          <TableRow class="bg-gray-50/80 hover:bg-gray-50/80">
            <TableHead class="min-w-56">
              {{ $t("rateCardEditPage.editor.meter") }}
            </TableHead>
            <TableHead
              v-for="(band, bandIndex) in bands"
              :key="bandIndex"
              class="min-w-48 align-top"
            >
              <div class="py-2">
                <p class="font-medium text-gray-700">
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
                    :aria-label="$t('rateCardV2.minimumBasis')"
                    :disabled="disabled"
                  />
                  <Button
                    type="button"
                    size="icon-sm"
                    variant="ghost"
                    class="text-gray-400 hover:text-red-600"
                    :aria-label="$t('common.delete')"
                    :disabled="disabled"
                    @click="removeTier(bandIndex - 1)"
                  >
                    <Trash2 />
                  </Button>
                </div>
              </div>
            </TableHead>
            <TableHead class="min-w-64 align-top">
              <span class="block py-2">{{ $t("rateCardV2.otherSettings") }}</span>
            </TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          <template
            v-for="baseItem in editor.base.items"
            :key="baseItem.selectorId"
          >
            <TableRow>
              <TableCell class="whitespace-normal align-top">
                <div class="flex items-start gap-1">
                  <Button
                    v-if="editor.mode === 'SCHEDULED'"
                    type="button"
                    size="icon-sm"
                    variant="ghost"
                    :aria-label="
                      expandedAlternate.includes(baseItem.selectorId)
                        ? $t('rateCardV2.collapseAlternate')
                        : $t('rateCardV2.expandAlternate')
                    "
                    @click="toggleAlternate(baseItem.selectorId)"
                  >
                    <ChevronDown
                      v-if="expandedAlternate.includes(baseItem.selectorId)"
                    />
                    <ChevronRight v-else />
                  </Button>
                  <div class="pt-1.5">
                    <p class="font-medium text-gray-900">
                      {{ $t(`rateCardV2.selectors.${baseItem.selectorId}`) }}
                    </p>
                    <p class="mt-1 text-[11px] text-gray-500">
                      {{
                        $t("rateCardV2.perQuantity", {
                          quantity: baseItem.pricingQuantity,
                        })
                      }}
                    </p>
                  </div>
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
                  :aria-label="
                    $t('rateCardV2.amountForBand', {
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
                    $t("rateCardV2.specRowCount", {
                      count:
                        itemFor(band, baseItem.selectorId)?.specRows.length ?? 0,
                    })
                  }}
                </Button>
              </TableCell>
              <TableCell class="whitespace-normal align-top">
                <div class="grid grid-cols-2 gap-2">
                  <div>
                    <span class="mb-1 block text-[11px] text-gray-500">
                      {{ $t("rateCardV2.unitMode") }}
                    </span>
                    <Select
                      :model-value="baseItem.mode"
                      :disabled="
                        disabled ||
                        !selectorOption(baseItem.selectorId)?.specTableAllowed
                      "
                      @update:model-value="
                        setSharedMode(baseItem.selectorId, $event)
                      "
                    >
                      <SelectTrigger class="w-full"><SelectValue /></SelectTrigger>
                      <SelectContent>
                        <SelectItem value="FLAT">
                          {{ $t("rateCardV2.flat") }}
                        </SelectItem>
                        <SelectItem
                          v-if="
                            selectorOption(baseItem.selectorId)?.specTableAllowed
                          "
                          value="SPEC_TABLE"
                        >
                          {{ $t("rateCardV2.specTable") }}
                        </SelectItem>
                      </SelectContent>
                    </Select>
                  </div>
                  <div>
                    <span class="mb-1 block text-[11px] text-gray-500">
                      {{ $t("rateCardEditPage.editor.quantity") }}
                    </span>
                    <Input
                      :model-value="baseItem.pricingQuantity"
                      inputmode="numeric"
                      :disabled="disabled"
                      @update:model-value="
                        setSharedQuantity(baseItem.selectorId, $event)
                      "
                    />
                  </div>
                </div>
                <Select
                  v-if="baseItem.selectorId === 'request'"
                  :model-value="baseItem.chargeTrigger ?? 'UPSTREAM_SUCCESS'"
                  :disabled="disabled"
                  @update:model-value="
                    setSharedTrigger(baseItem.selectorId, $event)
                  "
                >
                  <SelectTrigger class="mt-2 w-full"><SelectValue /></SelectTrigger>
                  <SelectContent>
                    <SelectItem value="UPSTREAM_SUCCESS">
                      {{ $t("rateCardEditPage.editor.triggerSuccess") }}
                    </SelectItem>
                    <SelectItem value="UPSTREAM_DISPATCHED">
                      {{ $t("rateCardEditPage.editor.triggerDispatched") }}
                    </SelectItem>
                  </SelectContent>
                </Select>
                <div class="mt-2 flex items-center justify-between gap-2">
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
                    {{ $t("rateCardV2.editSpecifications") }}
                  </Button>
                  <span v-else />
                  <Button
                    type="button"
                    size="icon-sm"
                    variant="ghost"
                    class="text-gray-400 hover:text-red-600"
                    :aria-label="
                      $t('rateCardEditPage.editor.removeMeter', {
                        meter: $t(
                          `rateCardV2.selectors.${baseItem.selectorId}`,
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
              v-if="
                editor.mode === 'SCHEDULED' &&
                baseItem.mode === 'FLAT' &&
                expandedAlternate.includes(baseItem.selectorId)
              "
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
                  :aria-label="$t('rateCardV2.alternateAmount', { currency })"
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
                  :alternate-expanded="
                    expandedAlternate.includes(baseItem.selectorId)
                  "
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
              {{ $t(`rateCardV2.selectors.${baseItem.selectorId}`) }}
            </p>
            <p class="mt-1 text-xs text-gray-500">
              {{
                $t("rateCardV2.perQuantity", {
                  quantity: baseItem.pricingQuantity,
                })
              }}
            </p>
          </div>
          <div class="flex gap-1">
            <Button
              v-if="editor.mode === 'SCHEDULED'"
              type="button"
              size="icon-sm"
              variant="outline"
              :aria-label="
                expandedAlternate.includes(baseItem.selectorId)
                  ? $t('rateCardV2.collapseAlternate')
                  : $t('rateCardV2.expandAlternate')
              "
              @click="toggleAlternate(baseItem.selectorId)"
            >
              <ChevronDown
                v-if="expandedAlternate.includes(baseItem.selectorId)"
              />
              <ChevronRight v-else />
            </Button>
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
          <div>
            <Label>{{ $t("rateCardV2.unitMode") }}</Label>
            <Select
              :model-value="baseItem.mode"
              :disabled="
                disabled ||
                !selectorOption(baseItem.selectorId)?.specTableAllowed
              "
              @update:model-value="setSharedMode(baseItem.selectorId, $event)"
            >
              <SelectTrigger class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="FLAT">{{ $t("rateCardV2.flat") }}</SelectItem>
                <SelectItem
                  v-if="selectorOption(baseItem.selectorId)?.specTableAllowed"
                  value="SPEC_TABLE"
                >
                  {{ $t("rateCardV2.specTable") }}
                </SelectItem>
              </SelectContent>
            </Select>
          </div>
          <div>
            <Label>{{ $t("rateCardEditPage.editor.quantity") }}</Label>
            <Input
              :model-value="baseItem.pricingQuantity"
              inputmode="numeric"
              class="mt-1.5"
              :disabled="disabled"
              @update:model-value="setSharedQuantity(baseItem.selectorId, $event)"
            />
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
            <Input
              v-if="
                editor.mode === 'SCHEDULED' &&
                expandedAlternate.includes(baseItem.selectorId)
              "
              :model-value="
                itemFor(band, baseItem.selectorId)?.flatAlternateAmount
              "
              :placeholder="$t('rateCardEditPage.editor.alternateAmount')"
              inputmode="decimal"
              class="mt-2"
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
            {{ $t("rateCardV2.editSpecifications") }}
          </Button>
          <RateCardSpecPriceEditor
            v-if="expandedSpec.includes(baseItem.selectorId)"
            :state="editor"
            :selector-id="baseItem.selectorId"
            :currency="currency"
            :alternate-expanded="
              expandedAlternate.includes(baseItem.selectorId)
            "
            :disabled="disabled"
          />
        </template>
      </section>
    </div>

    <div
      v-if="editor.mode === 'SCHEDULED'"
      class="space-y-4 border-t border-gray-100 pt-5"
    >
      <div class="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
        <div class="w-full sm:max-w-md">
          <Label for="rate-card-timezone">
            {{ $t("rateCardEditPage.editor.timezone") }}
          </Label>
          <Select v-model="editor.timezone" :disabled="disabled">
            <SelectTrigger id="rate-card-timezone" class="mt-1.5 w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent class="max-h-80">
              <SelectItem v-for="zone in timezones" :key="zone" :value="zone">
                {{ zone }}
              </SelectItem>
            </SelectContent>
          </Select>
        </div>
        <Button
          type="button"
          size="sm"
          variant="outline"
          :disabled="disabled || editor.windows.length >= 64"
          @click="addWindow"
        >
          <Clock3 class="h-4 w-4" />
          {{ $t("rateCardEditPage.editor.addWindow") }}
        </Button>
      </div>
      <div
        v-for="(window, index) in editor.windows"
        :key="index"
        class="grid grid-cols-1 gap-3 border-b border-gray-100 pb-4 sm:grid-cols-[1fr_1fr_1fr_auto] sm:items-end"
      >
        <div>
          <Label>{{ $t("rateCardEditPage.editor.days") }}</Label>
          <Select v-model="window.selectorKind" :disabled="disabled">
            <SelectTrigger class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="EVERY_DAY">
                {{ $t("rateCardEditPage.editor.everyDay") }}
              </SelectItem>
              <SelectItem value="WEEKDAYS">
                {{ $t("rateCardEditPage.editor.weekdays") }}
              </SelectItem>
              <SelectItem value="WEEKENDS">
                {{ $t("rateCardEditPage.editor.weekends") }}
              </SelectItem>
              <SelectItem value="EXPLICIT_DAYS">
                {{ $t("rateCardEditPage.editor.customDays") }}
              </SelectItem>
            </SelectContent>
          </Select>
          <Input
            v-if="window.selectorKind === 'EXPLICIT_DAYS'"
            class="mt-2"
            :model-value="window.weekdays.join(',')"
            :placeholder="$t('rateCardEditPage.editor.explicitDays')"
            :disabled="disabled"
            @update:model-value="setExplicitDays(index, $event)"
          />
        </div>
        <div>
          <Label>{{ $t("rateCardEditPage.editor.start") }}</Label>
          <Input
            v-model="window.start"
            type="time"
            class="mt-1.5 font-mono"
            :disabled="disabled"
          />
        </div>
        <div>
          <Label>{{ $t("rateCardEditPage.editor.end") }}</Label>
          <Input
            v-model="window.end"
            type="time"
            class="mt-1.5 font-mono"
            :disabled="disabled"
          />
        </div>
        <div class="flex gap-1">
          <Button
            type="button"
            size="icon-sm"
            variant="outline"
            :aria-label="$t('rateCardEditPage.editor.splitWindow')"
            :disabled="disabled"
            @click="splitCrossMidnightWindow(editor, index)"
          >
            <Scissors />
          </Button>
          <Button
            type="button"
            size="icon-sm"
            variant="ghost"
            class="text-gray-400 hover:text-red-600"
            :aria-label="$t('common.delete')"
            :disabled="disabled"
            @click="editor.windows.splice(index, 1)"
          >
            <Trash2 />
          </Button>
        </div>
      </div>
    </div>
  </section>
</template>
