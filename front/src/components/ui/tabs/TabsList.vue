<script setup lang="ts">
import type { TabsListProps } from "reka-ui";
import type { HTMLAttributes } from "vue";
import { reactiveOmit } from "@vueuse/core";
import { TabsList, useForwardProps } from "reka-ui";
import { cn } from "@/utils/cn";

const props = defineProps<
  TabsListProps & {
    class?: HTMLAttributes["class"];
  }
>();
const delegatedProps = reactiveOmit(props, "class");
const forwarded = useForwardProps(delegatedProps);
</script>

<template>
  <TabsList
    data-slot="tabs-list"
    v-bind="forwarded"
    :class="
      cn(
        'inline-flex min-h-11 w-full items-center gap-1 rounded-lg border border-gray-200 bg-gray-50 p-1 sm:min-h-10',
        props.class,
      )
    "
  >
    <slot />
  </TabsList>
</template>
