<script setup lang="ts">
import type { ProgressIndicatorProps } from "reka-ui";
import type { HTMLAttributes } from "vue";
import { ProgressIndicator as RekaProgressIndicator } from "reka-ui";
import { cn } from "@/utils/cn";

const props = defineProps<ProgressIndicatorProps & { class?: HTMLAttributes["class"] }>();
</script>

<template>
  <RekaProgressIndicator
    data-slot="progress-indicator"
    v-bind="props"
    :class="cn('h-full w-full flex-1 bg-gray-800 transition-transform duration-300', props.class)"
  />
</template>
