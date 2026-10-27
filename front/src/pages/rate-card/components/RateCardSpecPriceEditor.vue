<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { computed } from "vue";
import { Plus, Trash2 } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import {
  addSpecRow,
  type EditablePriceBand,
  type EditablePriceItem,
  type EditableSpecRow,
  type EditableProfileFields,
} from "../composables/pricingProfileEditor";

const props = defineProps<{
  state: Pick<EditableProfileFields, "mode" | "base" | "tiers">;
  selectorId: string;
  currency: string;
  disabled?: boolean;
}>();

type SpecField = Exclude<
  keyof EditableSpecRow,
  "primaryAmount" | "alternateAmount"
>;
type SpecDimension = keyof EditablePriceItem["specDimensions"];

const bands = computed(() => [props.state.base, ...props.state.tiers]);
const alternateVisible = computed(() => props.state.mode === "SCHEDULED");
const baseItem = computed(() => itemFor(props.state.base));

function itemFor(band: EditablePriceBand): EditablePriceItem | undefined {
  return band.items.find((item) => item.selectorId === props.selectorId);
}

function bandName(index: number): string {
  return index === 0
    ? "rateCardEditPage.editor.base"
    : "rateCardEditPage.editor.tier";
}

function setSpecDimension(dimension: SpecDimension, value: unknown): void {
  for (const band of bands.value) {
    const item = itemFor(band);
    if (item) item.specDimensions[dimension] = value === true;
  }
}

function setSpecField(index: number, field: SpecField, value: unknown): void {
  for (const band of bands.value) {
    const row = itemFor(band)?.specRows[index];
    if (row) row[field] = String(value);
  }
}

function setSpecAmount(
  band: EditablePriceBand,
  index: number,
  field: "primaryAmount" | "alternateAmount",
  value: unknown,
): void {
  const row = itemFor(band)?.specRows[index];
  if (row) row[field] = String(value);
}

function addSharedSpecRow(): void {
  if ((baseItem.value?.specRows.length ?? 128) >= 128) return;
  for (const band of bands.value) {
    const item = itemFor(band);
    if (item) addSpecRow(item);
  }
}

function removeSharedSpecRow(index: number): void {
  if ((baseItem.value?.specRows.length ?? 0) <= 1) return;
  for (const band of bands.value) itemFor(band)?.specRows.splice(index, 1);
}

function setDefaultEnabled(value: unknown): void {
  for (const band of bands.value) {
    const item = itemFor(band);
    if (item) item.specDefaultEnabled = value === true;
  }
}

function setDefaultAmount(
  band: EditablePriceBand,
  field: "specPrimaryDefaultAmount" | "specAlternateDefaultAmount",
  value: unknown,
): void {
  const item = itemFor(band);
  if (item) item[field] = String(value);
}
</script>

<template>
  <div v-if="baseItem" data-rate-card-spec-matrix class="space-y-4">
    <fieldset>
      <legend class="text-xs font-medium text-gray-700">
        {{ $t("rateCardV2.specDimensions") }}
      </legend>
      <div class="mt-2 flex flex-wrap gap-4">
        <label class="flex items-center gap-2 text-sm text-gray-700">
          <Checkbox
            :model-value="baseItem.specDimensions.pixel_size"
            :disabled="disabled"
            @update:model-value="setSpecDimension('pixel_size', $event)"
          />
          {{ $t("rateCardV2.pixelSize") }}
        </label>
        <label class="flex items-center gap-2 text-sm text-gray-700">
          <Checkbox
            :model-value="baseItem.specDimensions.resolution_tier"
            :disabled="disabled"
            @update:model-value="setSpecDimension('resolution_tier', $event)"
          />
          {{ $t("rateCardV2.resolutionTier") }}
        </label>
        <label class="flex items-center gap-2 text-sm text-gray-700">
          <Checkbox
            :model-value="baseItem.specDimensions.quality"
            :disabled="disabled"
            @update:model-value="setSpecDimension('quality', $event)"
          />
          {{ $t("rateCardV2.quality") }}
        </label>
      </div>
    </fieldset>

    <div class="hidden overflow-hidden border border-gray-200 md:block">
      <Table class="text-xs">
        <TableHeader>
          <TableRow class="bg-gray-50/80 hover:bg-gray-50/80">
            <TableHead class="min-w-80">
              {{ $t("rateCardV2.specification") }}
            </TableHead>
            <TableHead
              v-for="(_band, bandIndex) in bands"
              :key="bandIndex"
              class="min-w-44"
            >
              {{
                bandIndex === 0
                  ? $t(bandName(bandIndex))
                  : $t(bandName(bandIndex), { number: bandIndex })
              }}
            </TableHead>
            <TableHead class="w-12">
              <span class="sr-only">{{ $t("common.actions") }}</span>
            </TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          <template
            v-for="(row, rowIndex) in baseItem.specRows"
            :key="rowIndex"
          >
            <TableRow>
              <TableCell class="whitespace-normal align-top">
                <div class="grid grid-cols-2 gap-2">
                  <template v-if="baseItem.specDimensions.pixel_size">
                    <Input
                      :model-value="row.width"
                      inputmode="numeric"
                      :aria-label="$t('rateCardV2.width')"
                      :placeholder="$t('rateCardV2.width')"
                      :disabled="disabled"
                      @update:model-value="setSpecField(rowIndex, 'width', $event)"
                    />
                    <Input
                      :model-value="row.height"
                      inputmode="numeric"
                      :aria-label="$t('rateCardV2.height')"
                      :placeholder="$t('rateCardV2.height')"
                      :disabled="disabled"
                      @update:model-value="setSpecField(rowIndex, 'height', $event)"
                    />
                  </template>
                  <template v-if="baseItem.specDimensions.resolution_tier">
                    <Input
                      :model-value="row.resolutionNamespace"
                      :aria-label="$t('rateCardV2.resolutionNamespace')"
                      :placeholder="$t('rateCardV2.resolutionNamespace')"
                      :disabled="disabled"
                      @update:model-value="setSpecField(rowIndex, 'resolutionNamespace', $event)"
                    />
                    <Input
                      :model-value="row.resolutionValue"
                      :aria-label="$t('rateCardV2.resolutionValue')"
                      :placeholder="$t('rateCardV2.resolutionValue')"
                      :disabled="disabled"
                      @update:model-value="setSpecField(rowIndex, 'resolutionValue', $event)"
                    />
                  </template>
                  <template v-if="baseItem.specDimensions.quality">
                    <Input
                      :model-value="row.qualityNamespace"
                      :aria-label="$t('rateCardV2.qualityNamespace')"
                      :placeholder="$t('rateCardV2.qualityNamespace')"
                      :disabled="disabled"
                      @update:model-value="setSpecField(rowIndex, 'qualityNamespace', $event)"
                    />
                    <Input
                      :model-value="row.qualityValue"
                      :aria-label="$t('rateCardV2.qualityValue')"
                      :placeholder="$t('rateCardV2.qualityValue')"
                      :disabled="disabled"
                      @update:model-value="setSpecField(rowIndex, 'qualityValue', $event)"
                    />
                  </template>
                </div>
              </TableCell>
              <TableCell v-for="(band, bandIndex) in bands" :key="bandIndex">
                <Input
                  :model-value="itemFor(band)?.specRows[rowIndex]?.primaryAmount"
                  inputmode="decimal"
                  :aria-label="
                    $t('rateCardV2.specAmountLabel', {
                      number: rowIndex + 1,
                      band:
                        bandIndex === 0
                          ? $t(bandName(bandIndex))
                          : $t(bandName(bandIndex), { number: bandIndex }),
                      currency,
                    })
                  "
                  :disabled="disabled"
                  @update:model-value="setSpecAmount(band, rowIndex, 'primaryAmount', $event)"
                />
              </TableCell>
              <TableCell>
                <Button
                  type="button"
                  size="icon-sm"
                  variant="ghost"
                  class="text-gray-400 hover:text-red-600"
                  :aria-label="$t('common.delete')"
                  :disabled="disabled || baseItem.specRows.length <= 1"
                  @click="removeSharedSpecRow(rowIndex)"
                >
                  <Trash2 />
                </Button>
              </TableCell>
            </TableRow>
            <TableRow
              v-if="alternateVisible"
              class="bg-gray-50/60 hover:bg-gray-50/60"
            >
              <TableCell class="pl-6 text-gray-500">
                {{ $t("rateCardEditPage.editor.alternateAmount") }}
              </TableCell>
              <TableCell v-for="(band, bandIndex) in bands" :key="bandIndex">
                <Input
                  :model-value="itemFor(band)?.specRows[rowIndex]?.alternateAmount"
                  inputmode="decimal"
                  :placeholder="itemFor(band)?.specRows[rowIndex]?.primaryAmount"
                  :aria-label="
                    $t('rateCardV2.specAlternateAmountLabel', {
                      number: rowIndex + 1,
                      band:
                        bandIndex === 0
                          ? $t(bandName(bandIndex))
                          : $t(bandName(bandIndex), { number: bandIndex }),
                      currency,
                    })
                  "
                  :disabled="disabled"
                  @update:model-value="setSpecAmount(band, rowIndex, 'alternateAmount', $event)"
                />
              </TableCell>
              <TableCell />
            </TableRow>
          </template>

          <template v-if="baseItem.specDefaultEnabled">
            <TableRow>
              <TableCell class="font-medium text-gray-700">
                {{ $t("rateCardV2.unmatchedDefault") }}
              </TableCell>
              <TableCell v-for="(band, bandIndex) in bands" :key="bandIndex">
                <Input
                  :model-value="itemFor(band)?.specPrimaryDefaultAmount"
                  inputmode="decimal"
                  :aria-label="
                    $t('rateCardV2.defaultAmount', { currency }) +
                    ' ' +
                    (bandIndex === 0
                      ? $t(bandName(bandIndex))
                      : $t(bandName(bandIndex), { number: bandIndex }))
                  "
                  :disabled="disabled"
                  @update:model-value="setDefaultAmount(band, 'specPrimaryDefaultAmount', $event)"
                />
              </TableCell>
              <TableCell />
            </TableRow>
            <TableRow
              v-if="alternateVisible"
              class="bg-gray-50/60 hover:bg-gray-50/60"
            >
              <TableCell class="pl-6 text-gray-500">
                {{ $t("rateCardEditPage.editor.alternateAmount") }}
              </TableCell>
              <TableCell v-for="(band, bandIndex) in bands" :key="bandIndex">
                <Input
                  :model-value="itemFor(band)?.specAlternateDefaultAmount"
                  inputmode="decimal"
                  :placeholder="itemFor(band)?.specPrimaryDefaultAmount"
                  :aria-label="$t('rateCardV2.alternateAmount', { currency })"
                  :disabled="disabled"
                  @update:model-value="setDefaultAmount(band, 'specAlternateDefaultAmount', $event)"
                />
              </TableCell>
              <TableCell />
            </TableRow>
          </template>
        </TableBody>
      </Table>
    </div>

    <div class="divide-y divide-gray-100 rounded-lg border border-gray-200 md:hidden">
      <section
        v-for="(row, rowIndex) in baseItem.specRows"
        :key="rowIndex"
        class="space-y-3 p-3"
      >
        <div class="flex items-center justify-between">
          <p class="text-xs font-semibold text-gray-700">
            {{ $t("rateCardV2.specRow", { number: rowIndex + 1 }) }}
          </p>
          <Button
            type="button"
            size="icon-sm"
            variant="ghost"
            class="text-gray-400 hover:text-red-600"
            :aria-label="$t('common.delete')"
            :disabled="disabled || baseItem.specRows.length <= 1"
            @click="removeSharedSpecRow(rowIndex)"
          >
            <Trash2 />
          </Button>
        </div>
        <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <template v-if="baseItem.specDimensions.pixel_size">
            <div>
              <Label>{{ $t("rateCardV2.width") }}</Label>
              <Input
                :model-value="row.width"
                inputmode="numeric"
                class="mt-1.5"
                :disabled="disabled"
                @update:model-value="setSpecField(rowIndex, 'width', $event)"
              />
            </div>
            <div>
              <Label>{{ $t("rateCardV2.height") }}</Label>
              <Input
                :model-value="row.height"
                inputmode="numeric"
                class="mt-1.5"
                :disabled="disabled"
                @update:model-value="setSpecField(rowIndex, 'height', $event)"
              />
            </div>
          </template>
          <template v-if="baseItem.specDimensions.resolution_tier">
            <div>
              <Label>{{ $t("rateCardV2.resolutionNamespace") }}</Label>
              <Input
                :model-value="row.resolutionNamespace"
                class="mt-1.5"
                :disabled="disabled"
                @update:model-value="setSpecField(rowIndex, 'resolutionNamespace', $event)"
              />
            </div>
            <div>
              <Label>{{ $t("rateCardV2.resolutionValue") }}</Label>
              <Input
                :model-value="row.resolutionValue"
                class="mt-1.5"
                :disabled="disabled"
                @update:model-value="setSpecField(rowIndex, 'resolutionValue', $event)"
              />
            </div>
          </template>
          <template v-if="baseItem.specDimensions.quality">
            <div>
              <Label>{{ $t("rateCardV2.qualityNamespace") }}</Label>
              <Input
                :model-value="row.qualityNamespace"
                class="mt-1.5"
                :disabled="disabled"
                @update:model-value="setSpecField(rowIndex, 'qualityNamespace', $event)"
              />
            </div>
            <div>
              <Label>{{ $t("rateCardV2.qualityValue") }}</Label>
              <Input
                :model-value="row.qualityValue"
                class="mt-1.5"
                :disabled="disabled"
                @update:model-value="setSpecField(rowIndex, 'qualityValue', $event)"
              />
            </div>
          </template>
        </div>
        <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div v-for="(band, bandIndex) in bands" :key="bandIndex">
            <Label>
              {{
                bandIndex === 0
                  ? $t(bandName(bandIndex))
                  : $t(bandName(bandIndex), { number: bandIndex })
              }}
            </Label>
            <Input
              :model-value="itemFor(band)?.specRows[rowIndex]?.primaryAmount"
              inputmode="decimal"
              class="mt-1.5"
              :disabled="disabled"
              @update:model-value="setSpecAmount(band, rowIndex, 'primaryAmount', $event)"
            />
            <template v-if="alternateVisible">
              <Label class="mt-2">
                {{ $t("rateCardEditPage.editor.alternateAmount") }}
              </Label>
              <Input
                :model-value="itemFor(band)?.specRows[rowIndex]?.alternateAmount"
                inputmode="decimal"
                class="mt-1.5"
                :placeholder="itemFor(band)?.specRows[rowIndex]?.primaryAmount"
                :disabled="disabled"
                @update:model-value="setSpecAmount(band, rowIndex, 'alternateAmount', $event)"
              />
            </template>
          </div>
        </div>
      </section>
    </div>

    <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
      <label class="flex items-start gap-2 text-sm text-gray-700">
        <Checkbox
          :model-value="baseItem.specDefaultEnabled"
          :disabled="disabled"
          @update:model-value="setDefaultEnabled"
        />
        <span>
          <span class="font-medium">{{ $t("rateCardV2.unmatchedDefault") }}</span>
          <HelpHint :label="$t('common.details')" :content="$t('rateCardV2.unmatchedDefaultHint')" />
        </span>
      </label>
      <Button
        type="button"
        size="sm"
        variant="outline"
        :disabled="disabled || baseItem.specRows.length >= 128"
        @click="addSharedSpecRow"
      >
        <Plus class="h-4 w-4" />
        {{ $t("rateCardV2.addSpecRow") }}
      </Button>
    </div>

    <div
      v-if="baseItem.specDefaultEnabled"
      class="grid grid-cols-1 gap-3 rounded-lg border border-gray-200 p-3 md:hidden sm:grid-cols-2"
    >
      <div v-for="(band, bandIndex) in bands" :key="bandIndex">
        <Label>
          {{
            bandIndex === 0
              ? $t(bandName(bandIndex))
              : $t(bandName(bandIndex), { number: bandIndex })
          }}
        </Label>
        <Input
          :model-value="itemFor(band)?.specPrimaryDefaultAmount"
          inputmode="decimal"
          class="mt-1.5"
          :disabled="disabled"
          @update:model-value="setDefaultAmount(band, 'specPrimaryDefaultAmount', $event)"
        />
        <template v-if="alternateVisible">
          <Label class="mt-2">
            {{ $t("rateCardEditPage.editor.alternateAmount") }}
          </Label>
          <Input
            :model-value="itemFor(band)?.specAlternateDefaultAmount"
            inputmode="decimal"
            class="mt-1.5"
            :placeholder="itemFor(band)?.specPrimaryDefaultAmount"
            :disabled="disabled"
            @update:model-value="setDefaultAmount(band, 'specAlternateDefaultAmount', $event)"
          />
        </template>
      </div>
    </div>
  </div>
</template>
