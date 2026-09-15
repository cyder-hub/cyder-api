<script lang="ts" setup>
import type { DialogOverlayProps } from "reka-ui"
import type { HTMLAttributes } from "vue"
import { reactiveOmit } from "@vueuse/core"
import { DrawerOverlay } from "vaul-vue"
import { cn } from "@/utils/cn"
import { dialogLayerClasses, type DialogLayer } from "../dialog/layers"

const props = defineProps<DialogOverlayProps & {
  class?: HTMLAttributes["class"]
  layer?: DialogLayer
}>()

const delegatedProps = reactiveOmit(props, "class", "layer")
</script>

<template>
  <DrawerOverlay
    data-slot="drawer-overlay"
    :data-modal-layer="props.layer ?? 'base'"
    v-bind="delegatedProps"
    :class="cn('data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0 fixed inset-0 bg-black/80', dialogLayerClasses[props.layer ?? 'base'].overlay, props.class)"
  />
</template>
