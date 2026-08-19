<script setup lang="ts">
import type { TabsTriggerProps } from "reka-ui";
import type { HTMLAttributes } from "vue";
import { reactiveOmit } from "@vueuse/core";
import { TabsTrigger, useForwardProps } from "reka-ui";
import { cn } from "@/utils/cn";

const props = defineProps<
  TabsTriggerProps & {
    class?: HTMLAttributes["class"];
  }
>();
const delegatedProps = reactiveOmit(props, "class");
const forwarded = useForwardProps(delegatedProps);
</script>

<template>
  <TabsTrigger
    data-slot="tabs-trigger"
    v-bind="forwarded"
    :class="
      cn(
        'inline-flex min-h-9 min-w-0 flex-1 items-center justify-center rounded-md border border-transparent px-2.5 py-1.5 text-sm font-medium text-gray-500 transition-colors outline-none hover:text-gray-900 focus-visible:ring-2 focus-visible:ring-gray-400 focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:border-gray-200 data-[state=active]:bg-white data-[state=active]:text-gray-900 sm:flex-none sm:px-4',
        props.class,
      )
    "
  >
    <slot />
  </TabsTrigger>
</template>
