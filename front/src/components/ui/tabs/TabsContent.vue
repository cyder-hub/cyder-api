<script setup lang="ts">
import type { TabsContentProps } from "reka-ui";
import type { HTMLAttributes } from "vue";
import { reactiveOmit } from "@vueuse/core";
import { TabsContent, useForwardProps } from "reka-ui";
import { cn } from "@/utils/cn";

const props = defineProps<
  TabsContentProps & {
    class?: HTMLAttributes["class"];
  }
>();
const delegatedProps = reactiveOmit(props, "class");
const forwarded = useForwardProps(delegatedProps);
</script>

<template>
  <TabsContent
    data-slot="tabs-content"
    v-bind="forwarded"
    :class="
      cn(
        'min-h-0 flex-1 outline-none focus-visible:ring-2 focus-visible:ring-gray-400 focus-visible:ring-inset',
        props.class,
      )
    "
  >
    <slot />
  </TabsContent>
</template>
