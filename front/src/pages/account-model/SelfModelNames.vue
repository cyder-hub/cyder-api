<script setup lang="ts">
import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { useAppI18n } from "@/i18n";
import type { ConnectionNameOption } from "./connectionGuideState";

defineProps<{ names: ConnectionNameOption[]; limit: number }>();
defineEmits<{ copy: [name: string] }>();
const { t } = useAppI18n();
</script>

<template>
  <div
    class="flex min-w-0 flex-wrap items-start gap-x-2 gap-y-1"
    data-model-names
  >
    <Button
      v-for="entry in names.slice(0, limit)"
      :key="entry.name"
      variant="ghost"
      class="h-auto min-h-7 max-w-full justify-start whitespace-normal break-all rounded-sm px-1.5 py-0.5 text-left font-mono text-xs font-normal leading-5 hover:underline underline-offset-4"
      :class="
        entry.kind === 'logical'
          ? 'text-sky-700 hover:bg-sky-50 hover:text-sky-800'
          : 'text-foreground hover:bg-muted'
      "
      :aria-label="`${t('selfModels.copy')}: ${entry.name}`"
      :data-copy-model-name="entry.name"
      :data-model-name-kind="entry.kind"
      @click="$emit('copy', entry.name)"
      >{{ entry.name }}</Button
    >
    <Popover v-if="names.length > limit">
      <PopoverTrigger as-child
        ><Button
          variant="ghost"
          size="sm"
          class="h-7 px-1.5 text-xs text-muted-foreground"
          >{{
            t("selfModels.moreNames", { count: names.length - limit })
          }}</Button
        ></PopoverTrigger
      >
      <PopoverContent
        class="flex max-h-64 w-[min(24rem,calc(100vw-2rem))] flex-col items-start gap-1 overflow-y-auto p-2"
        align="start"
      >
        <Button
          v-for="entry in names.slice(limit)"
          :key="entry.name"
          variant="ghost"
          class="h-auto min-h-7 max-w-full justify-start whitespace-normal break-all rounded-sm px-1.5 py-0.5 text-left font-mono text-xs font-normal leading-5 hover:underline underline-offset-4"
          :class="
            entry.kind === 'logical'
              ? 'text-sky-700 hover:bg-sky-50 hover:text-sky-800'
              : 'text-foreground hover:bg-muted'
          "
          :aria-label="`${t('selfModels.copy')}: ${entry.name}`"
          :data-copy-model-name="entry.name"
          :data-model-name-kind="entry.kind"
          @click="$emit('copy', entry.name)"
          >{{ entry.name }}</Button
        >
      </PopoverContent>
    </Popover>
    <p v-if="!names.length" class="text-xs text-muted-foreground">
      {{ t("selfModels.noCallableNames") }}
    </p>
  </div>
</template>
