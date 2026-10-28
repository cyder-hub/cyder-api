<script setup lang="ts">
import type { HTMLAttributes } from "vue";
import { computed, nextTick, onUnmounted, ref } from "vue";
import { Info } from "lucide-vue-next";

import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { Button } from "@/components/ui/button";
import { cn } from "@/utils/cn";

defineOptions({ inheritAttrs: false });

const props = withDefaults(
  defineProps<{
    label?: string;
    content?: string;
    side?: "top" | "right" | "bottom" | "left";
    align?: "start" | "center" | "end";
    class?: HTMLAttributes["class"];
    contentClass?: HTMLAttributes["class"];
    text?: boolean;
  }>(),
  {
    label: "Help",
    content: "",
    side: "top",
    align: "center",
    class: "",
    contentClass: "",
  },
);

const open = ref(false);
let closeTimer: ReturnType<typeof setTimeout> | undefined;
onUnmounted(() => clearTimeout(closeTimer));
const hasFinePointer = computed(() => {
  if (typeof window === "undefined" || !window.matchMedia) {
    return false;
  }
  return window.matchMedia("(hover: hover) and (pointer: fine)").matches;
});

function showOnHover() {
  clearTimeout(closeTimer);
  if (hasFinePointer.value) {
    open.value = true;
  }
}

function hideOnHover() {
  if (hasFinePointer.value) {
    closeTimer = setTimeout(() => { open.value = false; }, 150);
  }
}

function showOnFocus(event: FocusEvent) {
  if ((event.target as HTMLElement).matches(":focus-visible")) open.value = true;
}

function showOnClick() {
  clearTimeout(closeTimer);
  // Clicking an already hovered trigger must keep its details available.
  void nextTick(() => { open.value = true; });
}

function handleKeydown(event: KeyboardEvent) {
  if (event.key === "Escape") {
    open.value = false;
  }
}
</script>

<template>
  <Popover v-model:open="open">
    <PopoverTrigger as-child>
      <Button
        v-bind="$attrs"
        variant="ghost"
        :size="null"
        :aria-label="props.label"
        data-help-hint
        :style="props.text ? { font: 'inherit' } : undefined"
        :class="
          cn(
            'size-5 shrink-0 align-middle text-gray-400 hover:text-gray-700',
            props.text && 'h-auto w-auto align-baseline',
            props.class,
          )
        "
        @focus="showOnFocus"
        @click.stop="showOnClick"
        @mouseenter="showOnHover"
        @mouseleave="hideOnHover"
        @keydown.stop="handleKeydown"
      >
        <slot name="icon"><Info class="h-4 w-4" aria-hidden="true" /></slot>
      </Button>
    </PopoverTrigger>
    <PopoverContent
      :side="props.side"
      :align="props.align"
      :class="
        cn(
          'w-72 rounded-lg border-gray-200 bg-white p-3 text-sm leading-6 text-gray-600 shadow-sm',
          props.contentClass,
        )
      "
      @mouseenter="showOnHover"
      @mouseleave="hideOnHover"
      @open-auto-focus.prevent
      @close-auto-focus.prevent
    >
      <slot>
        {{ props.content }}
      </slot>
    </PopoverContent>
  </Popover>
</template>
