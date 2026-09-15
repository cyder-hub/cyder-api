<script setup lang="ts">
import type { HTMLAttributes } from "vue";
import { cn } from "@/utils/cn";

const props = defineProps<{ class?: HTMLAttributes["class"] }>();
</script>

<template>
  <div :class="cn('flex items-center gap-1.5 sm:gap-2', props.class)">
    <slot />
  </div>
</template>
