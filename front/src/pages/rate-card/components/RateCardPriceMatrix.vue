<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import type {
  ImageSpecKey,
  PriceBand,
  PriceItem,
  PriceProfile,
  PricingPayload,
  PricingPayloadV3,
  ScheduledPricing,
  UnitPrice,
} from "@/services/types";
import { formatPicoAmount } from "../composables/rateCardNumbers";
import { selectorId } from "../composables/pricingProfileEditor";
import { usePricingQuantityText } from "../composables/pricingQuantity";

const props = defineProps<{ pricing: PricingPayload | PricingPayloadV3; currency: string }>();
const { t } = useI18n();
const quantityText = usePricingQuantityText();

interface MatrixRow {
  id: string;
  item: PriceItem;
}

const primaryProfile = computed<PriceProfile | null>(
  () =>
    props.pricing.standard ?? props.pricing.scheduled?.default_profile ?? null,
);
const alternateProfile = computed<PriceProfile | null>(
  () => props.pricing.scheduled?.alternate_profile ?? null,
);
const scheduled = computed(() => props.pricing.scheduled);
const legacySchedule = computed<ScheduledPricing | null>(() => scheduled.value && "windows" in scheduled.value ? scheduled.value : null);
const sharedScheduleId = computed(() => scheduled.value && "schedule_id" in scheduled.value ? scheduled.value.schedule_id : null);
const bands = computed<PriceBand[]>(() =>
  primaryProfile.value
    ? [primaryProfile.value.base, ...primaryProfile.value.tiers]
    : [],
);
const rows = computed<MatrixRow[]>(() =>
  (primaryProfile.value?.base.items ?? []).map((item) => ({
    id: selectorId(item.selector),
    item,
  })),
);

function bandLabel(index: number): string {
  return index === 0
    ? t("rateCardEditPage.editor.base")
    : t("rateCardEditPage.editor.tier", { number: index });
}

function bandTitle(band: PriceBand, index: number): string {
  return index === 0
    ? bandLabel(0)
    : `${bandLabel(index)} · ${t("rateCardV2.bandFrom", { value: band.min_basis_quantity })}`;
}

function itemFor(
  profile: PriceProfile | null,
  bandIndex: number,
  selector: string,
): PriceItem | undefined {
  const band = bandIndex === 0 ? profile?.base : profile?.tiers[bandIndex - 1];
  return band?.items.find((item) => selectorId(item.selector) === selector);
}

function unitAmount(unit: UnitPrice | undefined): string {
  if (!unit) return t("common.notAvailable");
  if (unit.mode === "FLAT") {
    return `${formatPicoAmount(unit.amount_picos)} ${props.currency}`;
  }
  return t("rateCardV2.specRowCount", { count: unit.rows.length });
}

function specTable(item: PriceItem | undefined) {
  return item?.unit_price.mode === "SPEC_TABLE" ? item.unit_price : null;
}

function specRows(item: PriceItem | undefined) {
  return specTable(item)?.rows ?? [];
}

function unitAmountOf(
  profile: PriceProfile | null,
  bandIndex: number,
  selector: string,
): string {
  return unitAmount(itemFor(profile, bandIndex, selector)?.unit_price);
}

function specAmountOf(
  profile: PriceProfile | null,
  bandIndex: number,
  selector: string,
  rowIndex: number,
): string {
  const row = specRows(itemFor(profile, bandIndex, selector))[rowIndex];
  return row
    ? `${formatPicoAmount(row.amount_picos)} ${props.currency}`
    : t("common.notAvailable");
}

function specTitle(spec: ImageSpecKey): string {
  return [
    spec.width != null && spec.height != null
      ? `${spec.width}×${spec.height}`
      : "",
    spec.resolution_tier
      ? `${spec.resolution_tier.namespace}:${spec.resolution_tier.value}`
      : "",
    spec.quality ? `${spec.quality.namespace}:${spec.quality.value}` : "",
  ]
    .filter(Boolean)
    .join(" ");
}

function dimensionText(item: PriceItem): string {
  const dimensions = specTable(item)?.dimensions;
  return t("rateCardV2.dimensionSummary", {
    pixel: dimensions?.pixel_size ? t("common.yes") : t("common.no"),
    resolution: dimensions?.resolution_tier ? t("common.yes") : t("common.no"),
    quality: dimensions?.quality ? t("common.yes") : t("common.no"),
  });
}

function unmatchedText(item: PriceItem): string {
  const price = specTable(item)?.unmatched_spec_default_price ?? null;
  return price == null
    ? t("rateCardV2.noUnmatchedDefault")
    : t("rateCardV2.explicitUnmatchedDefault", {
        amount: formatPicoAmount(price),
        currency: props.currency,
      });
}

function triggerLabel(item: PriceItem): string | null {
  if (selectorId(item.selector) !== "request") return null;
  return item.charge_trigger === "UPSTREAM_DISPATCHED"
    ? t("rateCardEditPage.editor.triggerDispatched")
    : t("rateCardEditPage.editor.triggerSuccess");
}
</script>

<template>
  <div data-rate-card-price-matrix class="space-y-3">
    <div v-if="legacySchedule" class="text-xs text-gray-500">
      <p>{{ $t("rateCardV2.profiles.default") }} · {{ $t("rateCardV2.scheduleWindowCount", { count: legacySchedule.windows.length }) }} · {{ legacySchedule.timezone }}</p>
      <ul class="mt-1 flex flex-wrap gap-x-3 gap-y-1"><li v-for="(window, index) in legacySchedule.windows" :key="index">{{ window.day_selector.kind }}<template v-if="window.day_selector.kind === 'EXPLICIT_DAYS'"> {{ window.day_selector.weekdays.join(',') }}</template> · {{ String(Math.floor(window.start_minute / 60)).padStart(2, '0') }}:{{ String(window.start_minute % 60).padStart(2, '0') }}–{{ String(Math.floor(window.end_minute / 60)).padStart(2, '0') }}:{{ String(window.end_minute % 60).padStart(2, '0') }}</li></ul>
      <p class="mt-1">{{ $t("rateCardV3.legacyReadOnly") }}</p>
    </div>
    <div v-if="sharedScheduleId !== null" class="text-xs text-gray-500"><RouterLink class="font-medium text-gray-900 underline underline-offset-2" :to="{ name: RouteName.PricingScheduleEdit, params: { id: sharedScheduleId } }">{{ $t("rateCardV3.scheduleReference", { id: sharedScheduleId }) }}</RouterLink><p class="mt-1">{{ $t("rateCardV3.currentVsRequest") }}</p></div>

    <div
      class="hidden overflow-hidden rounded-lg border border-gray-200 md:block"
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
              class="min-w-40"
            >
              {{ bandTitle(band, bandIndex) }}
            </TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          <template v-for="row in rows" :key="row.id">
            <TableRow>
              <TableCell class="whitespace-normal align-top">
                <p class="font-medium text-gray-900">
                  {{ $t(`rateCardV2.selectors.${row.id}`) }}
                </p>
                <p class="mt-1 text-[11px] text-gray-500">
                  {{ quantityText(row.id, row.item.unit_price.pricing_quantity)
                  }}<template v-if="triggerLabel(row.item)">
                    · {{ triggerLabel(row.item) }}</template
                  >
                </p>
              </TableCell>
              <TableCell
                v-for="(_band, bandIndex) in bands"
                :key="bandIndex"
                class="align-top font-mono"
              >
                {{ unitAmountOf(primaryProfile, bandIndex, row.id) }}
              </TableCell>
            </TableRow>
            <TableRow
              v-if="alternateProfile"
              class="bg-gray-50/60 hover:bg-gray-50/60"
            >
              <TableCell class="pl-6 text-gray-500">
                {{ $t("rateCardEditPage.editor.alternateAmount") }}
              </TableCell>
              <TableCell
                v-for="(_band, bandIndex) in bands"
                :key="bandIndex"
                class="font-mono"
              >
                {{ unitAmountOf(alternateProfile, bandIndex, row.id) }}
              </TableCell>
            </TableRow>
            <TableRow v-if="specTable(row.item)">
              <TableCell :colspan="bands.length + 1" class="p-4">
                <p class="text-gray-600">{{ dimensionText(row.item) }}</p>
                <div
                  class="mt-3 overflow-hidden rounded border border-gray-200 bg-white"
                >
                  <Table class="text-xs">
                    <TableHeader>
                      <TableRow class="bg-gray-50/80 hover:bg-gray-50/80">
                        <TableHead class="min-w-56">
                          {{ $t("rateCardV2.specification") }}
                        </TableHead>
                        <TableHead
                          v-for="(_band, bandIndex) in bands"
                          :key="bandIndex"
                          class="min-w-32"
                        >
                          {{ bandTitle(bands[bandIndex]!, bandIndex) }}
                        </TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      <template
                        v-for="(specRow, rowIndex) in specRows(row.item)"
                        :key="rowIndex"
                      >
                        <TableRow>
                          <TableCell class="whitespace-normal font-mono">
                            {{ specTitle(specRow.spec) }}
                          </TableCell>
                          <TableCell
                            v-for="(_band, bandIndex) in bands"
                            :key="bandIndex"
                            class="font-mono"
                          >
                            {{ specAmountOf(primaryProfile, bandIndex, row.id, rowIndex) }}
                          </TableCell>
                        </TableRow>
                        <TableRow
                          v-if="alternateProfile"
                          class="bg-gray-50/60 hover:bg-gray-50/60"
                        >
                          <TableCell class="pl-6 text-gray-500">
                            {{ $t("rateCardEditPage.editor.alternateAmount") }}
                          </TableCell>
                          <TableCell
                            v-for="(_band, bandIndex) in bands"
                            :key="bandIndex"
                            class="font-mono"
                          >
                            {{
                              specAmountOf(
                                alternateProfile,
                                bandIndex,
                                row.id,
                                rowIndex,
                              )
                            }}
                          </TableCell>
                        </TableRow>
                      </template>
                    </TableBody>
                  </Table>
                </div>
                <p class="mt-2 text-gray-600">{{ unmatchedText(row.item) }}</p>
              </TableCell>
            </TableRow>
          </template>
        </TableBody>
      </Table>
    </div>

    <div
      class="divide-y divide-gray-100 rounded-lg border border-gray-200 md:hidden"
    >
      <section v-for="row in rows" :key="row.id" class="space-y-2 p-3">
        <div>
          <p class="text-sm font-medium text-gray-900">
            {{ $t(`rateCardV2.selectors.${row.id}`) }}
          </p>
          <p class="mt-1 text-xs text-gray-500">
            {{ quantityText(row.id, row.item.unit_price.pricing_quantity)
            }}<template v-if="triggerLabel(row.item)">
              · {{ triggerLabel(row.item) }}</template
            >
          </p>
        </div>
        <dl class="space-y-1 text-xs">
          <div
            v-for="(band, bandIndex) in bands"
            :key="bandIndex"
            class="flex items-start justify-between gap-3"
          >
            <dt class="text-gray-500">{{ bandTitle(band, bandIndex) }}</dt>
            <dd class="text-right font-mono">
              {{ unitAmountOf(primaryProfile, bandIndex, row.id) }}
            </dd>
          </div>
          <template v-if="alternateProfile">
            <div
              v-for="(band, bandIndex) in bands"
              :key="`alternate-${bandIndex}`"
              class="flex items-start justify-between gap-3"
            >
              <dt class="text-gray-500">
                {{ bandTitle(band, bandIndex) }} ·
                {{ $t("rateCardEditPage.editor.alternateAmount") }}
              </dt>
              <dd class="text-right font-mono">
                {{ unitAmountOf(alternateProfile, bandIndex, row.id) }}
              </dd>
            </div>
          </template>
        </dl>
        <dl
          v-if="specTable(row.item)"
          class="space-y-1 rounded border border-gray-200 bg-white p-2 text-xs"
        >
          <div
            v-for="(specRow, rowIndex) in specRows(row.item)"
            :key="rowIndex"
            class="space-y-1 border-b border-gray-100 pb-1 last:border-0 last:pb-0"
          >
            <p class="font-mono text-gray-700">{{ specTitle(specRow.spec) }}</p>
            <div
              v-for="(band, bandIndex) in bands"
              :key="bandIndex"
              class="flex items-start justify-between gap-3"
            >
              <span class="text-gray-500">{{ bandTitle(band, bandIndex) }}</span>
              <span class="text-right font-mono">
                {{ specAmountOf(primaryProfile, bandIndex, row.id, rowIndex) }}
              </span>
            </div>
            <template v-if="alternateProfile">
              <div
                v-for="(band, bandIndex) in bands"
                :key="`spec-alternate-${bandIndex}`"
                class="flex items-start justify-between gap-3"
              >
                <span class="text-gray-500">
                  {{ bandTitle(band, bandIndex) }} ·
                  {{ $t("rateCardEditPage.editor.alternateAmount") }}
                </span>
                <span class="text-right font-mono">
                  {{
                    specAmountOf(
                      alternateProfile,
                      bandIndex,
                      row.id,
                      rowIndex,
                    )
                  }}
                </span>
              </div>
            </template>
          </div>
          <p class="pt-1 text-gray-600">{{ dimensionText(row.item) }}</p>
          <p class="text-gray-600">{{ unmatchedText(row.item) }}</p>
        </dl>
      </section>
    </div>
  </div>
</template>
