<script setup lang="ts">
import type { HTMLAttributes } from "vue";
import { computed, ref } from "vue";
import { PinInputInput, injectPinInputRootContext } from "reka-ui";
import { cn } from "@/utils/cn";

const props = defineProps<{
  index: number;
  name?: string;
  class?: HTMLAttributes["class"];
}>();

const context = injectPinInputRootContext();
const focused = ref(false);
const value = computed(() => {
  const digit = context.currentModelValue.value[props.index];
  return digit === undefined ? "" : String(digit);
});
</script>

<template>
  <div
    :class="
      cn(
        'relative flex h-12 min-w-0 flex-1 items-center justify-center rounded-lg border bg-white font-mono text-xl font-semibold tabular-nums shadow-xs transition-[border-color,background-color,box-shadow] duration-150',
        value ? 'border-gray-300 bg-gray-50 text-gray-950' : 'border-gray-200 text-gray-400',
        focused ? 'border-gray-900 bg-white ring-2 ring-gray-900/10' : '',
        props.class,
      )
    "
  >
    <PinInputInput
      :index="index"
      :name="name"
      class="absolute inset-0 z-10 h-full w-full cursor-text opacity-0 outline-none disabled:cursor-not-allowed"
      @focus="focused = true"
      @blur="focused = false"
    />
    <span aria-hidden="true">{{ value || "·" }}</span>
  </div>
</template>
