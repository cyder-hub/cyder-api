<script setup lang="ts">
import type { ComboboxInputEmits, ComboboxInputProps } from "reka-ui";
import type { HTMLAttributes } from "vue";
import { reactiveOmit } from "@vueuse/core";
import { Search } from "lucide-vue-next";
import { ComboboxInput, useForwardPropsEmits } from "reka-ui";
import { cn } from "@/utils/cn";

defineOptions({ inheritAttrs: false });
const props = defineProps<ComboboxInputProps & { class?: HTMLAttributes["class"] }>();
const emits = defineEmits<ComboboxInputEmits>();
const forwarded = useForwardPropsEmits(reactiveOmit(props, "class"), emits);
</script>

<template>
  <div data-slot="combobox-input-wrapper" class="flex shrink-0 items-center gap-2 border-b px-3">
    <Search class="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
    <ComboboxInput
      data-slot="combobox-input"
      v-bind="{ ...$attrs, ...forwarded }"
      :class="cn('placeholder:text-muted-foreground flex h-10 w-full min-w-0 bg-transparent py-3 text-sm outline-none disabled:cursor-not-allowed disabled:opacity-50', props.class)"
    />
  </div>
</template>
