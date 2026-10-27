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
  <component :is="desktop ? Dialog : Drawer" :open="open" v-bind="desktop ? {} : { direction: 'bottom', shouldScaleBackground: false, handleOnly: true }" @update:open="value => { if (!value) emit('close'); }">
    <component
      :is="desktop ? DialogContent : DrawerContent"
      v-bind="desktop ? { showCloseButton: false } : {}"
      :aria-describedby="undefined"
      :class="desktop
        ? 'w-[calc(100vw-4rem)] max-w-5xl gap-0 overflow-hidden p-0 shadow-none [padding-bottom:0] sm:w-[calc(100vw-4rem)] sm:max-w-5xl sm:gap-0 sm:p-0 sm:[max-height:90dvh] sm:[padding-bottom:0]'
        : 'h-[calc(100dvh-max(1rem,env(safe-area-inset-top)))] gap-0 overflow-hidden border-t shadow-none outline-none data-[vaul-drawer-direction=bottom]:mt-0 data-[vaul-drawer-direction=bottom]:max-h-[calc(100dvh-max(1rem,env(safe-area-inset-top)))] data-[vaul-drawer-direction=bottom]:rounded-t-2xl'"
      data-self-record-overview
      :data-overview-layout="desktop ? 'dialog' : 'drawer'"
      @close-auto-focus="closeAutoFocus"
    >
      <div class="flex shrink-0 items-center justify-between gap-3 border-b border-border px-4 py-3 md:px-6">
        <component :is="desktop ? DialogTitle : DrawerTitle" class="text-base font-semibold">{{ t('selfRecords.detail') }}</component>
        <Button type="button" variant="ghost" size="icon" :aria-label="t('common.close')" data-self-record-close data-vaul-no-drag @click="emit('close')"><X /></Button>
      </div>
      <div class="min-h-0 flex-1 overflow-y-auto overscroll-contain p-4 [padding-bottom:max(1rem,env(safe-area-inset-bottom))] md:p-6" data-self-record-overview-content data-vaul-no-drag>
        <slot />
      </div>
    </component>
  </component>
</template>
