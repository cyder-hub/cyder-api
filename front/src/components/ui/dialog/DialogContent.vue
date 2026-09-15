<script setup lang="ts">
import type { DialogContentEmits, DialogContentProps } from "reka-ui";
import type { HTMLAttributes } from "vue";
import { reactiveOmit } from "@vueuse/core";
import { X } from "lucide-vue-next";
import {
  DialogClose,
  DialogContent,
  DialogPortal,
  injectDialogRootContext,
  useForwardPropsEmits,
} from "reka-ui";
import { cn } from "@/utils/cn";
import { useAppI18n } from "@/i18n";
import DialogOverlay from "./DialogOverlay.vue";
import {
  dialogLayerClasses,
  hasOpenPopupLayer,
  type DialogLayer,
} from "./layers";

defineOptions({
  inheritAttrs: false,
});

const props = withDefaults(
  defineProps<
    DialogContentProps & {
      class?: HTMLAttributes["class"];
      overlayClass?: HTMLAttributes["class"];
      showCloseButton?: boolean;
      layer?: DialogLayer;
    }
  >(),
  {
    showCloseButton: true,
    layer: "base",
  },
);
const emits = defineEmits<DialogContentEmits>();

const delegatedProps = reactiveOmit(props, "class", "overlayClass", "layer");

const forwarded = useForwardPropsEmits(delegatedProps, emits);
const { t } = useAppI18n();
const dialogContext = injectDialogRootContext();

function handleKeydown(event: KeyboardEvent): void {
  if (event.key !== "Escape" && event.key !== "Esc" && event.keyCode !== 27) return;
  if (event.defaultPrevented || hasOpenPopupLayer(document)) return;
  event.preventDefault();
  event.stopPropagation();
  dialogContext.onOpenChange(false);
}
</script>

<template>
  <DialogPortal>
    <DialogOverlay
      :layer="props.layer"
      :data-modal-layer="props.layer"
      :class="cn(dialogLayerClasses[props.layer].overlay, props.overlayClass)"
    />
    <DialogContent
      data-slot="dialog-content"
      :data-modal-layer="props.layer"
      v-bind="{ ...$attrs, ...forwarded }"
      @keydown.capture="handleKeydown"
      :class="
        cn(
          'bg-background data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0 data-[state=closed]:zoom-out-95 data-[state=open]:zoom-in-95 fixed top-[50%] left-[50%] flex w-[calc(100%-1rem)] max-w-[calc(100%-1rem)] translate-x-[-50%] translate-y-[-50%] flex-col gap-4 overflow-y-auto rounded-xl border p-4 shadow-lg duration-200 [max-height:calc(100dvh-env(safe-area-inset-top)-env(safe-area-inset-bottom)-1rem)] [padding-bottom:calc(env(safe-area-inset-bottom)+1rem)] sm:w-full sm:max-w-lg sm:gap-5 sm:p-6 sm:[max-height:min(90dvh,48rem)] sm:[padding-bottom:1.5rem] [&>[data-slot=dialog-header]]:shrink-0 [&>[data-slot=dialog-footer]]:shrink-0',
          dialogLayerClasses[props.layer].content,
          props.class,
        )
      "
    >
      <slot />

      <DialogClose
        v-if="showCloseButton"
        data-slot="dialog-close"
        class="ring-offset-background focus:ring-ring data-[state=open]:bg-accent data-[state=open]:text-muted-foreground absolute top-3 right-3 rounded-md p-2 opacity-70 transition-opacity hover:opacity-100 focus:ring-2 focus:ring-offset-2 focus:outline-hidden disabled:pointer-events-none sm:top-4 sm:right-4 sm:p-1 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4"
      >
        <X />
        <span class="sr-only">{{ t("ui.dialog.close") }}</span>
      </DialogClose>
    </DialogContent>
  </DialogPortal>
</template>
