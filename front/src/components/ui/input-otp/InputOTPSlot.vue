<script setup lang="ts">
import type { HTMLAttributes } from "vue";
import { PinInputInput } from "reka-ui";
import { cn } from "@/utils/cn";

const props = defineProps<{
  index: number;
  class?: HTMLAttributes["class"];
}>();
</script>

<template>
  <PinInputInput
    :index="index"
    :data-otp-index="index"
    :class="cn(
      'size-7 rounded-md border border-input bg-background p-0 text-center font-mono text-base tabular-nums text-foreground outline-none placeholder:text-muted-foreground/50 focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring/30 disabled:opacity-50',
      props.class,
    )"
  />
</template>
