<script setup lang="ts">
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { selfQueryReason } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";
import { onBeforeUnmount, ref } from "vue";
import { Button } from "@/components/ui/button";
import { Popover, PopoverAnchor, PopoverContent } from "@/components/ui/popover";
import { useAppI18n } from "@/i18n";
import { accountVerificationState, onAccountVerificationChange } from "@/services/accountScope";
import { getSelfModelPrices } from "@/services/selfModels";
import type { SelfModelPrices, SelfScenePrice } from "@/services/types/selfModels";
import { formatTimestamp } from "@/utils/datetime";
import { selectorId } from "@/pages/rate-card/composables/pricingProfileEditor";
import SelfPriceMatrix from "./SelfPriceMatrix.vue";

const props = defineProps<{ modelId: number; accessRevision: number }>();
const emit = defineEmits<{ stale: [] }>();
const { t, locale } = useAppI18n();
const open = ref(false);
const data = ref<SelfModelPrices | null>(null);
const loading = ref(false);
const failed = ref(false);
const failureReason = ref<SelfQueryReason>("UNAVAILABLE");
let controller: AbortController | null = null;
let focusTimer: number | null = null;

async function fetchPrice(): Promise<void> {
  controller?.abort();
  const current = new AbortController();
  controller = current;
  data.value = null;
  failed.value = false; failureReason.value = "UNAVAILABLE";
  loading.value = true;
  try {
    const result = await getSelfModelPrices(props.modelId, current.signal);
    if (current.signal.aborted || controller !== current) return;
    if (result.access_revision !== props.accessRevision) {
      emit("stale");
      close();
      return;
    }
    data.value = result;
  } catch (failure) {
    if (!current.signal.aborted && controller === current) { failed.value = true; failureReason.value = selfQueryReason(failure); }
  } finally {
    if (controller === current) { loading.value = false; controller = null; }
  }
}
function openPrice(): void {
  if (open.value || accountVerificationState().pending) return;
  open.value = true;
  void fetchPrice();
}
function openOnFocus(): void {
  if (focusTimer !== null) window.clearTimeout(focusTimer);
  focusTimer = window.setTimeout(() => { focusTimer = null; openPrice(); }, 0);
}
function close(): void {
  failed.value = false; failureReason.value = "UNAVAILABLE";
  if (focusTimer !== null) { window.clearTimeout(focusTimer); focusTimer = null; }
  controller?.abort(); controller = null; open.value = false; data.value = null; loading.value = false;
}
function onOpen(next: boolean): void { if (next) openPrice(); else close(); }
const stopVerification = onAccountVerificationChange((state) => { if (state.pending) close(); });
onBeforeUnmount(() => { stopVerification(); close(); });

function profileLabel(value: string | null): string | null {
  switch (value) {
    case "STANDARD": return t("rateCardV2.profiles.standard");
    case "PERIODIC_DEFAULT": return t("rateCardV2.profiles.default");
    case "PERIODIC_ALTERNATE": return t("rateCardV2.profiles.alternate");
    default: return null;
  }
}

function tierBasisLabel(scene: SelfScenePrice): string | null {
  if (!scene.tier_basis || scene.bands.length < 2) return null;
  const id = selectorId({ kind: "USAGE", key: scene.tier_basis });
  if (id === "token_input_aggregate") return t("rateCardV2.tierBasisAllInput");
  return id ? t(`rateCardV2.selectors.${id}`) : t("rateCardV2.tierBasisLegacy");
}
</script>

<template>
  <Popover :open="open" @update:open="onOpen">
    <PopoverAnchor as-child>
      <span class="inline-flex" @mouseenter="openPrice" @focusin="openOnFocus">
        <Button variant="outline" size="sm" :aria-expanded="open" @focusin="openOnFocus" @click="openPrice" @keydown.enter="openPrice" @keydown.space.prevent="openPrice">{{ t("selfModels.price") }}</Button>
      </span>
    </PopoverAnchor>
    <PopoverContent class="max-h-[min(80dvh,42rem)] w-[min(52rem,calc(100vw-2rem))] space-y-4 overflow-y-auto p-4" align="end" @open-auto-focus.prevent>
      <p v-if="loading" role="status" class="text-sm text-gray-500">{{ t("common.loading") }}</p>
      <SelfErrorNotice v-else-if="failed" context="query" :reason="failureReason" :title="t('selfModels.priceFailed')" retry-read @retry="fetchPrice" />
      <template v-else-if="data">
        <p class="text-xs text-gray-500">{{ t("selfModels.quotedAt") }}: {{ formatTimestamp(data.quoted_at, locale) }}</p>
        <section v-for="scene in data.scenes" :key="scene.scene" class="space-y-3 border-t border-gray-100 pt-3">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <h3 class="text-sm font-semibold text-gray-900">{{ t(`modelCapabilities.items.${scene.scene}.label`) }}</h3>
            <span class="text-xs font-medium" :class="scene.status === 'PRICE_UNAVAILABLE' ? 'text-amber-700' : 'text-gray-700'">{{ t(`selfModels.priceStatus.${scene.status}`) }}</span>
          </div>
          <template v-if="scene.status === 'METERED'">
            <div class="flex flex-wrap gap-x-4 gap-y-1 text-xs text-gray-500">
              <span v-if="scene.currency">{{ t("selfModels.currency") }}: {{ scene.currency }}</span>
              <span v-if="profileLabel(scene.selected_profile)">{{ profileLabel(scene.selected_profile) }}</span>
              <span v-if="scene.adjustment_factor_ppm !== null && scene.adjustment_factor_ppm !== 1_000_000">{{ t("selfModels.adjustment") }}: ×{{ scene.adjustment_factor_ppm / 1_000_000 }}</span>
              <span v-if="scene.rate_card_effective_from !== null">{{ t("selfModels.effectiveFrom") }}: {{ formatTimestamp(scene.rate_card_effective_from, locale) }}</span>
              <span v-if="scene.valid_until !== null">{{ t("selfModels.validUntil") }}: {{ formatTimestamp(scene.valid_until, locale) }}</span>
            </div>
            <p v-if="tierBasisLabel(scene)" class="text-xs text-gray-500">{{ t("selfModels.tierBasis") }}: {{ tierBasisLabel(scene) }}</p>
            <SelfPriceMatrix :scene="scene" />
          </template>
        </section>
        <p class="border-t border-gray-100 pt-2 text-xs text-gray-500">{{ t("selfModels.priceNote") }}</p>
      </template>
    </PopoverContent>
  </Popover>
</template>
