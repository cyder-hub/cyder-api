<script setup lang="ts">
import type { HTMLAttributes } from "vue";
import { cn } from "@/utils/cn";

const props = withDefaults(
  defineProps<{
    class?: HTMLAttributes["class"];
    sticky?: boolean;
  }>(),
  {
    sticky: false,
  },
);
</script>

<template>
  <thead
    data-slot="table-header"
    :data-sticky="props.sticky ? 'true' : undefined"
    :class="
      cn(
        '[&_tr]:border-b',
        props.sticky && 'sticky top-0 z-10 bg-background',
        props.class,
      )
    "
  >
    <slot />
  </thead>
</template>
