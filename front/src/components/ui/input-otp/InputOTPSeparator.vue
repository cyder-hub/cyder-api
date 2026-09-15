<script setup lang="ts">
import type { HTMLAttributes } from "vue";
import { cn } from "@/utils/cn";

const props = defineProps<{ class?: HTMLAttributes["class"] }>();
</script>

<template>
  <div aria-hidden="true" :class="cn('text-gray-300', props.class)">
    <slot>—</slot>
  </div>
</template>
