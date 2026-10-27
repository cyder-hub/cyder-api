<script setup lang="ts">
import type { HTMLAttributes } from "vue";

import HelpHint from "@/components/HelpHint.vue";
import { cn } from "@/utils/cn";

const props = withDefaults(
  defineProps<{
    title: string;
    help?: string;
    helpLabel?: string;
    class?: HTMLAttributes["class"];
    titleClass?: HTMLAttributes["class"];
    actionsClass?: HTMLAttributes["class"];
  }>(),
  {
    help: "",
    helpLabel: "",
    class: "",
    titleClass: "",
    actionsClass: "",
  },
);
</script>

<template>
  <div
    v-if="$slots.actions || $slots.help || props.help"
    :class="cn('flex min-w-0 flex-wrap items-center justify-end gap-2', props.class, props.actionsClass)"
    data-page-toolbar
  >
    <HelpHint v-if="$slots.help" :label="props.helpLabel || props.title">
      <slot name="help" />
    </HelpHint>
    <HelpHint
      v-else-if="props.help"
      :label="props.helpLabel || props.title"
      :content="props.help"
    />
    <slot name="actions" />
  </div>
</template>
