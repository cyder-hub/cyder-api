<script setup lang="ts">
import { computed } from "vue";
import { Badge } from "@/components/ui/badge";
import type {
  PriceProfile,
  PricingPayload,
  RateCardVersionDetail,
  UnitPrice,
} from "@/services/types";
import { formatPicoAmount } from "../composables/rateCardNumbers";
import { selectorId } from "../composables/pricingProfileEditor";

const props = defineProps<{
  version?: RateCardVersionDetail;
  pricing?: PricingPayload;
  currency: string;
}>();
const payload = computed(() => props.pricing ?? props.version?.pricing ?? null);
const profiles = computed(() => {
  if (!payload.value) return [];
  if (payload.value.standard)
    return [{ key: "standard", profile: payload.value.standard }];
  if (payload.value.scheduled)
    return [
      { key: "default", profile: payload.value.scheduled.default_profile },
      { key: "alternate", profile: payload.value.scheduled.alternate_profile },
    ];
  return [];
});
function bands(profile: PriceProfile) {
  return [profile.base, ...profile.tiers];
}
function amount(unit: UnitPrice): string {
  return unit.mode === "FLAT" ? formatPicoAmount(unit.amount_picos) : "";
}
</script>

<template>
  <section
    class="space-y-4 rounded-xl border border-gray-200 bg-white p-4"
    data-rate-card-version-preview
  >
    <div class="flex flex-wrap items-center gap-2">
      <Badge variant="outline">{{ currency }}</Badge
      ><Badge v-if="version" variant="outline">v{{ version.version_no }}</Badge
      ><span class="text-xs text-gray-500">{{
        $t("rateCardV2.previewExact")
      }}</span>
    </div>
    <div v-for="entry in profiles" :key="entry.key" class="space-y-3">
      <h4 class="text-sm font-semibold text-gray-900">
        {{ $t(`rateCardV2.profiles.${entry.key}`) }}
      </h4>
      <article
        v-for="(band, bandIndex) in bands(entry.profile)"
        :key="bandIndex"
        class="rounded-lg border border-gray-200 p-3"
      >
        <p class="text-xs font-medium text-gray-600">
          {{
            bandIndex === 0
              ? $t("rateCardEditPage.editor.base")
              : $t("rateCardV2.bandFrom", { value: band.min_basis_quantity })
          }}
        </p>
        <div class="mt-2 space-y-2">
          <div
            v-for="item in band.items"
            :key="JSON.stringify(item.selector)"
            class="rounded-md bg-gray-50 p-3 text-xs"
          >
            <div class="flex flex-wrap items-center justify-between gap-2">
              <span class="font-medium text-gray-800">{{
                $t(`rateCardV2.selectors.${selectorId(item.selector)}`)
              }}</span
              ><span class="font-mono font-semibold">{{
                item.unit_price.mode === "FLAT"
                  ? `${amount(item.unit_price)} ${currency}`
                  : $t("rateCardV2.specTable")
              }}</span>
            </div>
            <p class="mt-1 text-gray-500">
              {{
                $t("rateCardV2.perQuantity", {
                  quantity: item.unit_price.pricing_quantity,
                })
              }}
            </p>
            <div
              v-if="item.unit_price.mode === 'SPEC_TABLE'"
              class="mt-3 space-y-2"
            >
              <p class="text-gray-600">
                {{
                  $t("rateCardV2.dimensionSummary", {
                    pixel: item.unit_price.dimensions.pixel_size
                      ? $t("common.yes")
                      : $t("common.no"),
                    resolution: item.unit_price.dimensions.resolution_tier
                      ? $t("common.yes")
                      : $t("common.no"),
                    quality: item.unit_price.dimensions.quality
                      ? $t("common.yes")
                      : $t("common.no"),
                  })
                }}
              </p>
              <div
                v-for="(row, rowIndex) in item.unit_price.rows"
                :key="rowIndex"
                class="grid grid-cols-1 gap-1 rounded border border-gray-200 bg-white p-2 sm:grid-cols-[1fr_auto]"
              >
                <span class="font-mono text-gray-600"
                  >{{
                    row.spec.width && row.spec.height
                      ? `${row.spec.width}×${row.spec.height}`
                      : ""
                  }}
                  {{
                    row.spec.resolution_tier
                      ? `${row.spec.resolution_tier.namespace}:${row.spec.resolution_tier.value}`
                      : ""
                  }}
                  {{
                    row.spec.quality
                      ? `${row.spec.quality.namespace}:${row.spec.quality.value}`
                      : ""
                  }}</span
                ><span class="font-mono font-semibold"
                  >{{ formatPicoAmount(row.amount_picos) }} {{ currency }}</span
                >
              </div>
              <p class="text-gray-600">
                {{
                  item.unit_price.unmatched_spec_default_price === null
                    ? $t("rateCardV2.noUnmatchedDefault")
                    : $t("rateCardV2.explicitUnmatchedDefault", {
                        amount: formatPicoAmount(
                          item.unit_price.unmatched_spec_default_price,
                        ),
                        currency,
                      })
                }}
              </p>
            </div>
          </div>
        </div>
      </article>
    </div>
    <div
      v-if="payload?.scheduled"
      class="rounded-lg bg-gray-50 p-3 text-xs text-gray-600"
    >
      <p>{{ payload.scheduled.timezone }}</p>
      <p class="mt-1">
        {{
          $t("rateCardV2.scheduleWindowCount", {
            count: payload.scheduled.windows.length,
          })
        }}
      </p>
    </div>
  </section>
</template>
