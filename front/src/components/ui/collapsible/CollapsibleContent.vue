<script setup lang="ts">
import type { CollapsibleContentProps } from "reka-ui";
import type { HTMLAttributes } from "vue";
import { CollapsibleContent as RekaCollapsibleContent } from "reka-ui";
import { cn } from "@/utils/cn";

const props = defineProps<CollapsibleContentProps & { class?: HTMLAttributes["class"] }>();
</script>

<template>
  <RekaCollapsibleContent
    data-slot="collapsible-content"
    v-bind="props"
    :class="cn('overflow-hidden text-sm data-[state=closed]:animate-accordion-up data-[state=open]:animate-accordion-down', props.class)"
  >
    <slot />
  </RekaCollapsibleContent>
</template>
