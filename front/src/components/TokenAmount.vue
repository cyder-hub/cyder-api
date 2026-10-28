<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import HelpHint from "@/components/HelpHint.vue";
import { formatIntegerString, formatTokenCount } from "@/utils/exactAmounts";

const props = defineProps<{ value: string | number | bigint | null | undefined; hint?: string }>();
const { t, locale } = useI18n();
const display = computed(() => formatTokenCount(props.value ?? "0", locale.value) ?? formatTokenCount("0", locale.value)!);
const detail = computed(() => formatIntegerString(props.value == null ? null : String(props.value), locale.value) ?? t("homeStats.noValidData"));
const showExact = computed(() => /^\d+$/.test(String(props.value)) && BigInt(props.value!) >= 1_000_000n);
</script>

<template>
  <span class="tabular-nums">
    <HelpHint v-if="showExact" text :label="detail" :content="detail" class="h-auto w-auto max-w-full rounded-sm p-0 text-inherit hover:bg-transparent hover:text-inherit" content-class="w-auto max-w-80 break-words tabular-nums">
      <template #icon>{{ display }}</template>
    </HelpHint>
    <template v-else>{{ display }}</template>
    <HelpHint v-if="hint" :label="t('homeStats.coverage')" :content="hint" class="ml-1 size-4" />
  </span>
</template>
