<script setup lang="ts">
import { computed } from "vue";
import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { useAppI18n } from "@/i18n";
import type { ConnectionNameOption } from "./connectionGuideState";

const props = withDefaults(
  defineProps<{
    names: ConnectionNameOption[];
    limit: number;
    variant?: "inline" | "compact";
  }>(),
  { variant: "inline" },
);
defineEmits<{ copy: [name: string] }>();
const { t } = useAppI18n();

const compactPrimary = computed(() => props.names[0] ?? null);
const compactOverflowCount = computed(() => Math.max(0, props.names.length - 1));
</script>

<template>
  <!-- Compact single-line strip for Cards: never wraps or stretches row height -->
  <div
    v-if="variant === 'compact'"
    class="flex h-6 w-full min-w-0 items-center gap-1.5"
    data-model-names
  >
    <Button
      v-if="compactPrimary"
      variant="ghost"
      class="h-6 min-h-0 sm:h-6 sm:min-h-0 min-w-0 shrink overflow-hidden justify-start rounded-md px-2 py-0 sm:py-0 text-left font-mono text-[11px] leading-6 font-normal transition-colors hover:underline underline-offset-4"
      :class="
        compactPrimary.kind === 'logical'
          ? 'bg-sky-50/90 text-sky-700 hover:bg-sky-100/80 hover:text-sky-800'
          : 'bg-gray-100/80 text-gray-600 hover:bg-gray-200/70 hover:text-gray-900'
      "
      :title="compactPrimary.name"
      :aria-label="`${t('selfModels.copy')}: ${compactPrimary.name}`"
      :data-copy-model-name="compactPrimary.name"
      :data-model-name-kind="compactPrimary.kind"
      @click="$emit('copy', compactPrimary.name)"
    >
      <span class="block min-w-0 truncate">{{ compactPrimary.name }}</span>
    </Button>

    <Popover v-if="compactOverflowCount > 0">
      <PopoverTrigger as-child>
        <Button
          variant="ghost"
          size="sm"
          class="h-6 min-h-0 sm:h-6 sm:min-h-0 shrink-0 rounded-md bg-gray-100/80 px-1.5 py-0 sm:py-0 text-[11px] font-medium text-gray-500 hover:bg-gray-200/70 hover:text-gray-900"
          :aria-label="t('selfModels.moreNames', { count: compactOverflowCount })"
        >
          +{{ compactOverflowCount }}
        </Button>
      </PopoverTrigger>
      <PopoverContent
        class="flex max-h-64 w-[min(24rem,calc(100vw-2rem))] flex-col gap-1 overflow-y-auto rounded-lg border-gray-200/90 bg-white p-2 shadow-sm"
        align="start"
      >
        <Button
          v-for="entry in names"
          :key="entry.name"
          variant="ghost"
          class="h-auto min-h-7 sm:h-auto sm:min-h-7 w-full justify-between gap-2 whitespace-normal break-all rounded-md px-2 py-1 sm:py-1 text-left font-mono text-xs font-normal leading-5 transition-colors hover:underline underline-offset-4"
          :class="
            entry.kind === 'logical'
              ? 'text-sky-700 hover:bg-sky-50/80 hover:text-sky-800'
              : 'text-gray-800 hover:bg-gray-100/80 hover:text-gray-900'
          "
          :aria-label="`${t('selfModels.copy')}: ${entry.name}`"
          :data-copy-model-name="entry.name"
          :data-model-name-kind="entry.kind"
          @click="$emit('copy', entry.name)"
        >{{ entry.name }}</Button>
      </PopoverContent>
    </Popover>
  </div>

  <!-- Inline multi-wrap chips for Table view -->
  <div
    v-else
    class="flex min-w-0 flex-wrap items-center gap-1.5"
    data-model-names
  >
    <Button
      v-for="entry in names.slice(0, limit)"
      :key="entry.name"
      variant="ghost"
      class="h-auto min-h-6 sm:h-auto sm:min-h-6 max-w-full justify-start whitespace-normal break-all rounded-md px-2 py-0.5 sm:py-0.5 text-left font-mono text-[11px] leading-4 font-normal transition-colors hover:underline underline-offset-4"
      :class="
        entry.kind === 'logical'
          ? 'bg-sky-50/90 text-sky-700 hover:bg-sky-100/80 hover:text-sky-800'
          : 'bg-gray-100/80 text-gray-800 hover:bg-gray-200/70 hover:text-gray-900'
      "
      :aria-label="`${t('selfModels.copy')}: ${entry.name}`"
      :data-copy-model-name="entry.name"
      :data-model-name-kind="entry.kind"
      @click="$emit('copy', entry.name)"
    >{{ entry.name }}</Button>

    <Popover v-if="names.length > limit">
      <PopoverTrigger as-child>
        <Button
          variant="ghost"
          size="sm"
          class="h-6 min-h-0 sm:h-6 sm:min-h-0 rounded-md px-1.5 py-0 sm:py-0 text-[11px] font-medium text-gray-500 hover:bg-gray-100 hover:text-gray-900"
        >
          {{ t("selfModels.moreNames", { count: names.length - limit }) }}
        </Button>
      </PopoverTrigger>
      <PopoverContent
        class="flex max-h-64 w-[min(24rem,calc(100vw-2rem))] flex-col items-start gap-1 overflow-y-auto rounded-lg border-gray-200/90 bg-white p-2 shadow-sm"
        align="start"
      >
        <Button
          v-for="entry in names.slice(limit)"
          :key="entry.name"
          variant="ghost"
          class="h-auto min-h-7 sm:h-auto sm:min-h-7 w-full justify-start whitespace-normal break-all rounded-md px-2 py-1 sm:py-1 text-left font-mono text-xs font-normal leading-5 transition-colors hover:underline underline-offset-4"
          :class="
            entry.kind === 'logical'
              ? 'text-sky-700 hover:bg-sky-50/80 hover:text-sky-800'
              : 'text-gray-800 hover:bg-gray-100/80 hover:text-gray-900'
          "
          :aria-label="`${t('selfModels.copy')}: ${entry.name}`"
          :data-copy-model-name="entry.name"
          :data-model-name-kind="entry.kind"
          @click="$emit('copy', entry.name)"
        >{{ entry.name }}</Button>
      </PopoverContent>
    </Popover>

    <p v-if="!names.length" class="text-xs text-gray-400">
      {{ t("selfModels.noCallableNames") }}
    </p>
  </div>
</template>
