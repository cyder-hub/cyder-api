<script setup lang="ts">
import type { ComboboxContentEmits, ComboboxContentProps } from "reka-ui";
import type { HTMLAttributes } from "vue";
import { reactiveOmit } from "@vueuse/core";
import { ComboboxContent, ComboboxPortal, useForwardPropsEmits } from "reka-ui";
import { dialogPopupLayerClass } from "@/components/ui/dialog/layers";
import { cn } from "@/utils/cn";

defineOptions({ inheritAttrs: false });
const props = withDefaults(defineProps<ComboboxContentProps & { class?: HTMLAttributes["class"] }>(), {
  position: "popper", align: "start", sideOffset: 4,
});
const emits = defineEmits<ComboboxContentEmits>();
const forwarded = useForwardPropsEmits(reactiveOmit(props, "class"), emits);
</script>

<template>
  <ComboboxPortal>
    <ComboboxContent
      data-slot="combobox-list"
      v-bind="{ ...$attrs, ...forwarded }"
      :class="cn('w-72 max-h-(--reka-combobox-content-available-height) origin-(--reka-combobox-content-transform-origin) overflow-hidden rounded-md border bg-popover text-popover-foreground outline-none', dialogPopupLayerClass, props.class)"
    >
      <slot />
    </ComboboxContent>
  </ComboboxPortal>
</template>
