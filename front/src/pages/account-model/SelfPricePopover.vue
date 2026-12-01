<script setup lang="ts">
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { selfQueryReason } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";
import { onBeforeUnmount, ref } from "vue";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { Coins, Info } from "lucide-vue-next";
import { Popover, PopoverAnchor, PopoverContent } from "@/components/ui/popover";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useAppI18n } from "@/i18n";
import { accountVerificationState, onAccountVerificationChange } from "@/services/accountScope";
import { getSelfModelPrices } from "@/services/selfModels";
import type { SelfModelPrices } from "@/services/types/selfModels";
import SelfPriceMatrix from "./SelfPriceMatrix.vue";

const HOVER_OPEN_DELAY_MS = 260;
const HOVER_CLOSE_DELAY_MS = 140;

const props = withDefaults(
  defineProps<{
    modelId: number;
    accessStateId: string;
    showLabel?: boolean;
    align?: "start" | "center" | "end";
  }>(),
  { showLabel: false, align: "end" },
);
const emit = defineEmits<{ stale: [] }>();
const { t } = useAppI18n();
const open = ref(false);
const pinned = ref(false);
const hintScene = ref<string | null>(null);
const data = ref<SelfModelPrices | null>(null);
const loading = ref(false);
const failed = ref(false);
const failureReason = ref<SelfQueryReason>("UNAVAILABLE");
let controller: AbortController | null = null;
let hoverTimer: number | null = null;
let focusTimer: number | null = null;
let closeTimer: number | null = null;

function cancelHover(): void {
  if (hoverTimer !== null) {
    window.clearTimeout(hoverTimer);
    hoverTimer = null;
  }
}
function cancelClose(): void {
  if (closeTimer !== null) {
    window.clearTimeout(closeTimer);
    closeTimer = null;
  }
}
function scheduleClose(): void {
  cancelHover();
  if (pinned.value) return;
  cancelClose();
  closeTimer = window.setTimeout(() => {
    closeTimer = null;
    if (!pinned.value && !document.querySelector(`[data-self-price="${props.modelId}"]:hover`)) close();
  }, HOVER_CLOSE_DELAY_MS);
}
function onHintOpen(scene: string, next: boolean): void {
  if (next) {
    cancelClose();
    hintScene.value = scene;
  } else if (hintScene.value === scene) {
    hintScene.value = null;
    scheduleClose();
  }
}
// Price hints live in portals outside the main price panel.
function trackPointer(event: PointerEvent): void {
  if (event.pointerType === "touch" || pinned.value) return;
  if (event.target instanceof Element && event.target.closest(`[data-self-price="${props.modelId}"]`)) cancelClose();
  else if (closeTimer === null) scheduleClose();
}
function onFocusOut(event: FocusEvent): void {
  if (pinned.value) return;
  const next = event.relatedTarget;
  if (!(next instanceof Element) || !next.closest(`[data-self-price="${props.modelId}"]`)) scheduleClose();
}

async function fetchPrice(): Promise<void> {
  controller?.abort();
  const current = new AbortController();
  controller = current;
  data.value = null;
  failed.value = false;
  failureReason.value = "UNAVAILABLE";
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
    if (!current.signal.aborted && controller === current) {
      failed.value = true;
      failureReason.value = selfQueryReason(failure);
    }
  } finally {
    if (controller === current) {
      loading.value = false;
      controller = null;
    }
  }
}

function openNow(pin: boolean): void {
  cancelHover();
  cancelClose();
  if (accountVerificationState().pending) return;
  if (pin) pinned.value = true;
  if (open.value) return;
  open.value = true;
  document.addEventListener("pointermove", trackPointer);
  void fetchPrice();
}

function openPrice(event?: Event): void {
  if (accountVerificationState().pending) return;
  if (event?.type === "mouseenter") {
    cancelClose();
    if (open.value || hoverTimer !== null) return;
    hoverTimer = window.setTimeout(() => {
      hoverTimer = null;
      openNow(false);
    }, HOVER_OPEN_DELAY_MS);
    return;
  }
  if (event?.type === "click" && open.value && pinned.value) {
    close();
    return;
  }
  openNow(event?.type === "click" || event?.type === "keydown");
}

function openOnFocus(event?: FocusEvent): void {
  const target = event?.target;
  if (target instanceof HTMLElement && !target.matches(":focus-visible")) return;
  if (focusTimer !== null) window.clearTimeout(focusTimer);
  focusTimer = window.setTimeout(() => {
    focusTimer = null;
    openNow(false);
  }, 0);
}

function close(): void {
  cancelHover();
  cancelClose();
  document.removeEventListener("pointermove", trackPointer);
  pinned.value = false;
  hintScene.value = null;
  failed.value = false;
  failureReason.value = "UNAVAILABLE";
  if (focusTimer !== null) {
    window.clearTimeout(focusTimer);
    focusTimer = null;
  }
  controller?.abort();
  controller = null;
  open.value = false;
  data.value = null;
  loading.value = false;
}

function onOpen(next: boolean): void {
  if (next) openNow(true);
  else close();
}

const stopVerification = onAccountVerificationChange((state) => {
  if (state.pending) close();
});
onBeforeUnmount(() => {
  stopVerification();
  close();
});
</script>

<template>
  <div class="inline-flex items-center gap-1">
    <Popover :open="open" @update:open="onOpen">
      <PopoverAnchor as-child>
        <span
          class="inline-flex"
          :data-self-price="modelId"
          @mouseenter="openPrice"
          @mouseleave="scheduleClose"
          @focusin="openOnFocus"
          @focusout="onFocusOut"
        >
          <Button
            variant="ghost"
            :size="showLabel ? 'sm' : 'icon'"
            class="h-7 min-h-0 sm:h-7 sm:min-h-0 rounded-md py-0 sm:py-0 text-gray-500 transition-colors hover:bg-gray-100 hover:text-gray-900"
            :class="[showLabel ? 'gap-1.5 px-2 text-xs font-medium' : 'w-7 sm:size-7', open && 'bg-gray-100 text-gray-900']"
            :aria-label="t('selfModels.price')"
            :aria-expanded="open"
            @focusin="openOnFocus"
            @click="openPrice"
            @keydown.enter="openPrice"
            @keydown.space.prevent="openPrice"
          >
            <Coins class="size-3.5 shrink-0" />
            <span v-if="showLabel">{{ t('selfModels.priceValue') }}</span>
          </Button>
        </span>
      </PopoverAnchor>
      <PopoverContent
        class="max-h-[min(80dvh,36rem)] w-[min(28rem,calc(100vw-2rem))] overflow-y-auto rounded-lg border-gray-200/90 bg-white p-3.5 shadow-sm"
        :data-self-price="modelId"
        :align="align"
        @mouseenter="cancelClose"
        @mouseleave="scheduleClose"
        @focusout="onFocusOut"
        @open-auto-focus.prevent
        @close-auto-focus.prevent
      >
        <div v-if="loading" role="status" class="space-y-2.5 py-1">
          <span class="sr-only">{{ t("common.loading") }}</span>
          <div class="flex items-center justify-between gap-3">
            <Skeleton class="h-4 w-20" />
            <Skeleton class="h-4 w-10" />
          </div>
          <Skeleton class="h-24 w-full rounded-md" />
        </div>

        <SelfErrorNotice
          v-else-if="failed"
          context="query"
          :reason="failureReason"
          :title="t('selfModels.priceFailed')"
          retry-read
          @retry="fetchPrice"
        />

        <div v-else-if="data" class="flex flex-col gap-3.5">
          <section v-for="scene in data.scenes" :key="scene.scene" class="min-w-0" :data-self-price-scene="scene.scene">
            <div class="mb-1.5 flex items-center justify-between gap-3 text-xs">
              <h3 class="font-semibold text-gray-900">{{ t(`modelCapabilities.items.${scene.scene}.label`) }}</h3>
              <div v-if="scene.status === 'METERED'" class="flex items-center gap-1 text-gray-500">
                <Tooltip
                  v-if="scene.schedule_name"
                  :open="hintScene === scene.scene"
                  :delay-duration="0"
                  @update:open="value => onHintOpen(scene.scene, value)"
                >
                  <TooltipTrigger as-child>
                    <Button
                      variant="ghost"
                      size="icon"
                      class="size-5 rounded-full text-gray-400 hover:bg-gray-100 hover:text-gray-700"
                      :aria-label="t('selfModels.periodInfo')"
                      data-self-price-period-trigger
                      @click="hintScene = hintScene === scene.scene ? null : scene.scene"
                    >
                      <Info class="size-3.5" />
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent
                    class="max-w-64 rounded-lg px-3 py-2 text-xs leading-5"
                    :data-self-price="modelId"
                    data-self-price-period-info
                    @mouseenter="cancelClose"
                    @mouseleave="scheduleClose"
                  >
                    <p class="font-medium text-white">{{ scene.schedule_name }}</p>
                    <p v-if="scene.schedule_description" class="mt-1 whitespace-pre-wrap break-words text-gray-300">
                      {{ scene.schedule_description }}
                    </p>
                  </TooltipContent>
                </Tooltip>
                <span class="rounded bg-gray-100 px-1.5 py-0.5 font-mono text-[11px] font-medium text-gray-600">
                  {{ scene.currency === 'CNY' ? '¥/M' : '$/M' }}
                </span>
              </div>
            </div>

            <SelfPriceMatrix v-if="scene.status === 'METERED'" :scene="scene" />

            <div
              v-else
              class="flex items-center justify-between gap-3 rounded-md border border-gray-100 bg-gray-50/70 px-2.5 py-2 text-xs"
              :data-self-price-status="scene.status"
            >
              <span class="flex items-center gap-1 text-gray-500">
                <span>{{ t('selfModels.priceValue') }}</span>
                <Tooltip
                  v-if="scene.status === 'PRICE_UNAVAILABLE'"
                  :open="hintScene === scene.scene"
                  :delay-duration="0"
                  @update:open="value => onHintOpen(scene.scene, value)"
                >
                  <TooltipTrigger as-child>
                    <Button
                      variant="ghost"
                      size="icon"
                      class="size-5 rounded-full text-gray-400 hover:bg-gray-100 hover:text-gray-700"
                      :aria-label="t('selfModels.price')"
                      data-self-price-unavailable-trigger
                      @click="hintScene = hintScene === scene.scene ? null : scene.scene"
                    >
                      <Info class="size-3.5" />
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent
                    class="rounded-lg px-3 py-2 text-xs"
                    :data-self-price="modelId"
                    data-self-price-unavailable-info
                    @mouseenter="cancelClose"
                    @mouseleave="scheduleClose"
                  >
                    {{ t('selfModels.priceStatus.PRICE_UNAVAILABLE') }}
                  </TooltipContent>
                </Tooltip>
              </span>
              <span class="font-medium text-gray-900">{{ scene.status === 'FREE' ? t('selfModels.free') : '/' }}</span>
            </div>
          </section>
        </div>
      </PopoverContent>
    </Popover>
  </div>
</template>
