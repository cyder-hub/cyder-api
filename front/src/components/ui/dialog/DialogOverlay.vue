<script setup lang="ts">
import type { DialogOverlayProps } from "reka-ui";
import type { HTMLAttributes } from "vue";
import { reactiveOmit } from "@vueuse/core";
import { DialogOverlay } from "reka-ui";
import { cn } from "@/utils/cn";
import { dialogLayerClasses, type DialogLayer } from "./layers";

const props = defineProps<
  DialogOverlayProps & {
    class?: HTMLAttributes["class"];
    layer?: DialogLayer;
  }
>();

const delegatedProps = reactiveOmit(props, "class", "layer");
</script>

<template>
  <DialogOverlay
    data-slot="dialog-overlay"
    :data-modal-layer="props.layer ?? 'base'"
    v-bind="delegatedProps"
    :class="
      cn(
        'data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0 fixed inset-0 bg-black/80',
        dialogLayerClasses[props.layer ?? 'base'].overlay,
        props.class,
      )
    "
  >
    <slot />
  </DialogOverlay>
</template>
