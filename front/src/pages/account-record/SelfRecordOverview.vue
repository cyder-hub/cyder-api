<script setup lang="ts">
import { useMediaQuery } from "@vueuse/core";
import { X } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogTitle } from "@/components/ui/dialog";
import { Drawer, DrawerContent, DrawerTitle } from "@/components/ui/drawer";
import { useAppI18n } from "@/i18n";

const props = defineProps<{ open: boolean }>();
const emit = defineEmits<{ close: []; closeAutoFocus: [event: Event] }>();
const { t } = useAppI18n();
const desktop = useMediaQuery("(min-width: 768px)");
function closeAutoFocus(event: Event) {
  if (props.open) event.preventDefault();
  else emit("closeAutoFocus", event);
}
</script>

<template>
  <component
    :is="desktop ? Dialog : Drawer"
    :open="open"
    v-bind="desktop ? {} : { direction: 'bottom', shouldScaleBackground: false, handleOnly: true }"
    @update:open="value => { if (!value) emit('close'); }"
  >
    <component
      :is="desktop ? DialogContent : DrawerContent"
      v-bind="desktop ? { showCloseButton: false } : {}"
      :aria-describedby="undefined"
      :class="desktop
        ? 'w-[calc(100vw-3rem)] max-w-3xl gap-0 overflow-hidden rounded-xl border-gray-200/90 bg-white p-0 shadow-lg [padding-bottom:0] sm:w-[calc(100vw-3rem)] sm:max-w-3xl sm:gap-0 sm:p-0 sm:[max-height:90dvh] sm:[padding-bottom:0]'
        : 'h-[calc(100dvh-max(1rem,env(safe-area-inset-top)))] gap-0 overflow-hidden border-t border-gray-200 bg-white shadow-none outline-none data-[vaul-drawer-direction=bottom]:mt-0 data-[vaul-drawer-direction=bottom]:max-h-[calc(100dvh-max(1rem,env(safe-area-inset-top)))] data-[vaul-drawer-direction=bottom]:rounded-t-2xl'"
      data-self-record-overview
      :data-overview-layout="desktop ? 'dialog' : 'drawer'"
      @close-auto-focus="closeAutoFocus"
    >
      <div class="flex shrink-0 items-center justify-between gap-3 border-b border-gray-100 bg-white px-5 py-3.5 md:px-6">
        <component :is="desktop ? DialogTitle : DrawerTitle" class="text-sm font-semibold tracking-tight text-gray-900">
          {{ t("selfRecords.detail") }}
        </component>
        <Button
          type="button"
          variant="ghost"
          size="icon"
          class="size-7 min-h-0 sm:size-7 sm:min-h-0 rounded-md text-gray-400 hover:bg-gray-100 hover:text-gray-900"
          :aria-label="t('common.close')"
          data-self-record-close
          data-vaul-no-drag
          @click="emit('close')"
        >
          <X class="size-4" />
        </Button>
      </div>
      <div
        class="min-h-0 flex-1 overflow-y-auto overscroll-contain px-5 py-5 [padding-bottom:max(1.25rem,env(safe-area-inset-bottom))] md:px-6"
        data-self-record-overview-content
        data-vaul-no-drag
      >
        <slot />
      </div>
    </component>
  </component>
</template>
