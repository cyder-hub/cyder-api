<script setup lang="ts">
import type { HTMLAttributes } from "vue";
import { cn } from "@/utils/cn";

const props = withDefaults(
  defineProps<{
    class?: HTMLAttributes["class"];
    containerClass?: HTMLAttributes["class"];
    scroll?: boolean;
  }>(),
  {
    scroll: false,
  },
);
</script>

<template>
  <div
    data-slot="table-container"
    :data-scroll-owner="props.scroll ? 'table' : 'horizontal-table'"
    :class="
      cn(
        'relative w-full overscroll-x-contain',
        props.scroll
          ? 'h-full min-h-0 overflow-auto overscroll-contain'
          : 'app-scroll-x overflow-x-auto overflow-y-hidden',
        props.containerClass,
      )
    "
  >
    <table
      data-slot="table"
      :class="cn('min-w-full w-max caption-bottom text-sm', props.class)"
    >
      <slot />
    </table>
  </div>
</template>
