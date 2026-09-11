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
    helpLabel: "Page help",
    class: "",
    titleClass: "",
    actionsClass: "",
  },
);
</script>

<template>
  <Teleport defer to="#app-page-actions">
    <div
      :class="cn('flex max-w-[55vw] min-w-0 items-center gap-2 overflow-x-auto sm:max-w-none [&_[data-slot=button]]:w-auto [&_[data-slot=button]]:shrink-0', props.actionsClass)"
    >
      <HelpHint v-if="$slots.help" :label="props.helpLabel">
        <slot name="help" />
      </HelpHint>
      <HelpHint
        v-else-if="props.help"
        :label="props.helpLabel"
        :content="props.help"
      />
      <slot name="actions" />
    </div>
  </Teleport>
</template>
