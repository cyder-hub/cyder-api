<script setup lang="ts">
import type { RadioGroupItemProps } from "reka-ui";
import type { HTMLAttributes } from "vue";
import { reactiveOmit } from "@vueuse/core";
import { RadioGroupIndicator, RadioGroupItem, useForwardProps } from "reka-ui";
import { Circle } from "lucide-vue-next";
import { cn } from "@/utils/cn";

const props = defineProps<RadioGroupItemProps & { class?: HTMLAttributes["class"] }>();
const forwarded = useForwardProps(reactiveOmit(props, "class"));
</script>

<template>
  <RadioGroupItem data-slot="radio-group-item" v-bind="forwarded" :class="cn('border-input text-primary focus-visible:border-ring focus-visible:ring-ring/50 size-4 shrink-0 rounded-full border outline-none focus-visible:ring-[3px] disabled:cursor-not-allowed disabled:opacity-50', props.class)">
    <slot>
      <RadioGroupIndicator class="flex items-center justify-center"><Circle class="size-2 fill-current" /></RadioGroupIndicator>
    </slot>
  </RadioGroupItem>
</template>
