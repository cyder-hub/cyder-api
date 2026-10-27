<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import HelpHint from "@/components/HelpHint.vue";
import { formatIntegerString, formatTokenCount } from "@/utils/exactAmounts";

const props = defineProps<{ value: string | number | bigint | null | undefined; partial?: boolean; hint?: string }>();
const { t, locale } = useI18n();
const display = computed(() => formatTokenCount(props.value ?? "0", locale.value) ?? formatTokenCount("0", locale.value)!);
const detail = computed(() => [
  formatIntegerString(props.value == null ? null : String(props.value), locale.value) ?? t("homeStats.noValidData"),
  props.partial ? t("homeStats.partial") : "", props.hint,
].filter(Boolean).join(" · "));
const showExact = computed(() => /^\d+$/.test(String(props.value)) && BigInt(props.value!) >= 1_000_000n);
</script>

<template>
  <HelpHint v-if="showExact" text :label="detail" :content="detail" class="h-auto w-auto max-w-full rounded-sm p-0 text-inherit hover:bg-transparent hover:text-inherit" content-class="w-auto max-w-80 break-words tabular-nums">
    <template #icon><span class="tabular-nums">{{ display }}</span></template>
  </HelpHint>
  <span v-else class="tabular-nums">{{ display }}<HelpHint v-if="partial || hint" :label="t('homeStats.partial')" :content="[partial ? t('homeStats.partial') : '', hint].filter(Boolean).join(' · ')" class="ml-1 size-4" /></span>
</template>
