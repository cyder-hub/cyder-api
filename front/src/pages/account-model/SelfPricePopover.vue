<script setup lang="ts">
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { selfQueryReason } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";
import { onBeforeUnmount, ref } from "vue";
import { Button } from "@/components/ui/button";
import { Coins, Info } from "lucide-vue-next";
import { Popover, PopoverAnchor, PopoverContent } from "@/components/ui/popover";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useAppI18n } from "@/i18n";
import { accountVerificationState, onAccountVerificationChange } from "@/services/accountScope";
import { getSelfModelPrices } from "@/services/selfModels";
import type { SelfModelPrices } from "@/services/types/selfModels";
import SelfPriceMatrix from "./SelfPriceMatrix.vue";

const props = defineProps<{ modelId: number; accessStateId: string }>();
const emit = defineEmits<{ stale: [] }>();
const { t } = useAppI18n();
const open = ref(false);
const hintScene = ref<string | null>(null);
const data = ref<SelfModelPrices | null>(null);
const loading = ref(false);
const failed = ref(false);
const failureReason = ref<SelfQueryReason>("UNAVAILABLE");
let controller: AbortController | null = null;
let focusTimer: number | null = null;
let closeTimer: number | null = null;
function cancelClose(): void { if (closeTimer !== null) { window.clearTimeout(closeTimer); closeTimer = null; } }
function scheduleClose(): void {
  cancelClose();
  closeTimer = window.setTimeout(() => {
    closeTimer = null;
    if (!document.querySelector(`[data-self-price="${props.modelId}"]:hover`)) close();
  }, 120);
}
function onHintOpen(scene: string, next: boolean): void {
  if (next) { cancelClose(); hintScene.value = scene; }
  else if (hintScene.value === scene) { hintScene.value = null; scheduleClose(); }
}
// Price hints live in portals outside the main price panel.
function trackPointer(event: PointerEvent): void {
  if (event.pointerType === 'touch') return;
  if (event.target instanceof Element && event.target.closest(`[data-self-price="${props.modelId}"]`)) cancelClose();
  else if (closeTimer === null) scheduleClose();
}
function onFocusOut(event: FocusEvent): void {
  const next = event.relatedTarget;
  if (!(next instanceof Element) || !next.closest(`[data-self-price="${props.modelId}"]`)) scheduleClose();
}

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
    if (result.access_state_id !== props.accessStateId) {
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
  cancelClose();
  if (open.value || accountVerificationState().pending) return;
  open.value = true;
  document.addEventListener('pointermove', trackPointer);
  void fetchPrice();
}
function openOnFocus(): void {
  if (focusTimer !== null) window.clearTimeout(focusTimer);
  focusTimer = window.setTimeout(() => { focusTimer = null; openPrice(); }, 0);
}
function close(): void {
  cancelClose();
  document.removeEventListener('pointermove', trackPointer);
  hintScene.value = null;
  failed.value = false; failureReason.value = "UNAVAILABLE";
  if (focusTimer !== null) { window.clearTimeout(focusTimer); focusTimer = null; }
  controller?.abort(); controller = null; open.value = false; data.value = null; loading.value = false;
}
function onOpen(next: boolean): void { if (next) openPrice(); else close(); }
const stopVerification = onAccountVerificationChange((state) => { if (state.pending) close(); });
onBeforeUnmount(() => { stopVerification(); close(); });

</script>

<template>
  <div class="inline-flex items-center gap-1">
  <Popover :open="open" @update:open="onOpen">
    <PopoverAnchor as-child>
      <span class="inline-flex" :data-self-price="modelId" @mouseenter="openPrice" @mouseleave="scheduleClose" @focusin="openOnFocus" @focusout="onFocusOut">
        <Button variant="ghost" size="icon" class="size-8 text-muted-foreground" :aria-label="t('selfModels.price')" :aria-expanded="open" @focusin="openOnFocus" @click="openPrice" @keydown.enter="openPrice" @keydown.space.prevent="openPrice"><Coins class="size-4" /></Button>
      </span>
    </PopoverAnchor>
    <PopoverContent class="max-h-[min(80dvh,36rem)] w-[min(28rem,calc(100vw-2rem))] overflow-y-auto p-3" :data-self-price="modelId" align="end" @mouseenter="cancelClose" @mouseleave="scheduleClose" @focusout="onFocusOut" @open-auto-focus.prevent @close-auto-focus.prevent>
      <p v-if="loading" role="status" class="text-sm text-gray-500">{{ t("common.loading") }}</p>
      <SelfErrorNotice v-else-if="failed" context="query" :reason="failureReason" :title="t('selfModels.priceFailed')" retry-read @retry="fetchPrice" />
      <div v-else-if="data" class="flex flex-col gap-3">
        <section v-for="scene in data.scenes" :key="scene.scene" class="min-w-0" :data-self-price-scene="scene.scene">
          <div class="mb-1 flex items-center justify-between gap-3 text-xs">
            <h3 class="font-medium">{{ t(`modelCapabilities.items.${scene.scene}.label`) }}</h3>
            <div v-if="scene.status === 'METERED'" class="flex items-center gap-1 text-muted-foreground">
              <Tooltip v-if="scene.schedule_name" :open="hintScene === scene.scene" :delay-duration="0" @update:open="value => onHintOpen(scene.scene, value)">
                <TooltipTrigger as-child><Button variant="ghost" size="icon" class="size-6" :aria-label="t('selfModels.periodInfo')" data-self-price-period-trigger @click="hintScene = hintScene === scene.scene ? null : scene.scene"><Info /></Button></TooltipTrigger>
                <TooltipContent class="max-w-64" :data-self-price="modelId" data-self-price-period-info @mouseenter="cancelClose" @mouseleave="scheduleClose"><p class="font-medium">{{ scene.schedule_name }}</p><p v-if="scene.schedule_description" class="mt-1 whitespace-pre-wrap break-words">{{ scene.schedule_description }}</p></TooltipContent>
              </Tooltip>
              <span>{{ scene.currency === 'CNY' ? '¥/M' : '$/M' }}</span>
            </div>
          </div>
          <SelfPriceMatrix v-if="scene.status === 'METERED'" :scene="scene" />
          <div v-else class="flex items-center justify-between gap-3 text-xs" :data-self-price-status="scene.status">
            <span class="flex items-center gap-1 text-muted-foreground">{{ t('selfModels.priceValue') }}<Tooltip v-if="scene.status === 'PRICE_UNAVAILABLE'" :open="hintScene === scene.scene" :delay-duration="0" @update:open="value => onHintOpen(scene.scene, value)"><TooltipTrigger as-child><Button variant="ghost" size="icon" class="size-6" :aria-label="t('selfModels.price')" data-self-price-unavailable-trigger @click="hintScene = hintScene === scene.scene ? null : scene.scene"><Info /></Button></TooltipTrigger><TooltipContent :data-self-price="modelId" data-self-price-unavailable-info @mouseenter="cancelClose" @mouseleave="scheduleClose">{{ t('selfModels.priceStatus.PRICE_UNAVAILABLE') }}</TooltipContent></Tooltip></span>
            <span class="font-medium">{{ scene.status === 'FREE' ? t('selfModels.free') : '/' }}</span>
          </div>
        </section>
      </div>
    </PopoverContent>
  </Popover>
  </div>
</template>
