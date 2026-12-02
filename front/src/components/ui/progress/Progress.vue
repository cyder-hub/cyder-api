<script setup lang="ts">
import type { ProgressRootProps } from "reka-ui";
import type { HTMLAttributes } from "vue";
import { ProgressRoot } from "reka-ui";
import { cn } from "@/utils/cn";

const props = defineProps<ProgressRootProps & { class?: HTMLAttributes["class"] }>();
</script>

<template>
  <ProgressRoot
    data-slot="progress"
    v-bind="props"
    :class="cn('relative h-2 w-full overflow-hidden rounded-full bg-gray-100', props.class)"
  >
    <slot />
  </ProgressRoot>
</template>
