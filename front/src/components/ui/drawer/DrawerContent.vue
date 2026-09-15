<script lang="ts" setup>
import type { DialogContentEmits, DialogContentProps } from "reka-ui"
import type { HTMLAttributes } from "vue"
import { reactiveOmit } from "@vueuse/core"
import { injectDialogRootContext, useForwardPropsEmits } from "reka-ui"
import { DrawerContent, DrawerPortal } from "vaul-vue"
import { cn } from "@/utils/cn"
import {
  dialogLayerClasses,
  hasOpenPopupLayer,
  type DialogLayer,
} from "../dialog/layers"
import DrawerOverlay from "./DrawerOverlay.vue"

defineOptions({
  inheritAttrs: false,
})

const props = withDefaults(defineProps<DialogContentProps & {
  class?: HTMLAttributes["class"]
  overlayClass?: HTMLAttributes["class"]
  layer?: DialogLayer
}>(), {
  layer: "base",
})
const emits = defineEmits<DialogContentEmits>()

const delegatedProps = reactiveOmit(props, "class", "overlayClass", "layer")
const forwarded = useForwardPropsEmits(delegatedProps, emits)
const dialogContext = injectDialogRootContext()

function handleKeydown(event: KeyboardEvent): void {
  if (event.key !== "Escape" && event.key !== "Esc" && event.keyCode !== 27) return
  if (event.defaultPrevented || hasOpenPopupLayer(document)) return
  event.preventDefault()
  event.stopPropagation()
  dialogContext.onOpenChange(false)
}
</script>

<template>
  <DrawerPortal>
    <DrawerOverlay
      :layer="props.layer"
      :data-modal-layer="props.layer"
      :class="cn(dialogLayerClasses[props.layer].overlay, props.overlayClass)"
    />
    <DrawerContent
      data-slot="drawer-content"
      :data-modal-layer="props.layer"
      v-bind="{ ...$attrs, ...forwarded }"
      @keydown.capture="handleKeydown"
      :class="cn(
        'group/drawer-content bg-background fixed flex h-auto flex-col',
        dialogLayerClasses[props.layer].content,
        'data-[vaul-drawer-direction=top]:inset-x-0 data-[vaul-drawer-direction=top]:top-0 data-[vaul-drawer-direction=top]:mb-24 data-[vaul-drawer-direction=top]:max-h-[80vh] data-[vaul-drawer-direction=top]:rounded-b-lg',
        'data-[vaul-drawer-direction=bottom]:inset-x-0 data-[vaul-drawer-direction=bottom]:bottom-0 data-[vaul-drawer-direction=bottom]:mt-24 data-[vaul-drawer-direction=bottom]:max-h-[80vh] data-[vaul-drawer-direction=bottom]:rounded-t-lg',
        'data-[vaul-drawer-direction=right]:inset-y-0 data-[vaul-drawer-direction=right]:right-0 data-[vaul-drawer-direction=right]:w-full data-[vaul-drawer-direction=right]:sm:w-4/5 data-[vaul-drawer-direction=right]:md:w-3/4 data-[vaul-drawer-direction=right]:lg:w-2/3 data-[vaul-drawer-direction=right]:xl:w-1/2 data-[vaul-drawer-direction=right]:border-l data-[vaul-drawer-direction=right]:border-gray-200',
        'data-[vaul-drawer-direction=left]:inset-y-0 data-[vaul-drawer-direction=left]:left-0 data-[vaul-drawer-direction=left]:w-full data-[vaul-drawer-direction=left]:sm:w-4/5 data-[vaul-drawer-direction=left]:md:w-3/4 data-[vaul-drawer-direction=left]:lg:w-2/3 data-[vaul-drawer-direction=left]:xl:w-1/2 data-[vaul-drawer-direction=left]:border-r data-[vaul-drawer-direction=left]:border-gray-200',
        props.class,
      )"
    >
      <div class="bg-muted mx-auto mt-4 hidden h-2 w-[100px] shrink-0 rounded-full group-data-[vaul-drawer-direction=bottom]/drawer-content:block" />
      <slot />
    </DrawerContent>
  </DrawerPortal>
</template>
