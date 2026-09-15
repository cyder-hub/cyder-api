<script setup lang="ts">
import type { CollapsibleTriggerProps } from "reka-ui";
import type { HTMLAttributes } from "vue";
import { ChevronDown } from "lucide-vue-next";
import { CollapsibleTrigger as RekaCollapsibleTrigger } from "reka-ui";
import { cn } from "@/utils/cn";

const props = defineProps<CollapsibleTriggerProps & { class?: HTMLAttributes["class"] }>();
</script>

<template>
  <RekaCollapsibleTrigger
    data-slot="collapsible-trigger"
    :class="
      cn(
        'group flex w-full items-center justify-between gap-3 text-left outline-none focus-visible:ring-2 focus-visible:ring-gray-400 focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50',
        props.class,
      )
    "
  >
    <slot />
    <ChevronDown class="size-4 shrink-0 text-gray-400 transition-transform duration-200 group-data-[state=open]:rotate-180" aria-hidden="true" />
  </RekaCollapsibleTrigger>
</template>
