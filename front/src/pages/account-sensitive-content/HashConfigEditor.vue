<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { computed } from "vue";
import { useAppI18n } from "@/i18n";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type {
  DigestLength,
  HashConfig,
  SensitiveLimits,
} from "@/services/types/selfSensitiveContent";
import { effectiveAffixes, utf8Bytes, validateHash } from "./policyState";

const props = defineProps<{
  modelValue: HashConfig;
  limits: SensitiveLimits;
  defaultPrefix: string;
  defaultSuffix: string;
  idPrefix: string;
}>();
const emit = defineEmits<{ "update:modelValue": [value: HashConfig] }>();
const { t } = useAppI18n();
const affixes = computed(() =>
  effectiveAffixes(props.modelValue, props.defaultPrefix, props.defaultSuffix),
);
const error = computed(() =>
  validateHash(
    props.modelValue,
    props.limits,
    props.defaultPrefix,
    props.defaultSuffix,
  ),
);
function update(field: "prefix" | "suffix", value: string | number): void {
  emit("update:modelValue", { ...props.modelValue, [field]: String(value) });
}
</script>

<template>
  <div class="flex flex-col gap-3.5">
    <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
      <div
        v-for="field in ['prefix', 'suffix'] as const"
        :key="field"
        class="flex min-w-0 flex-col gap-1.5"
      >
        <div class="flex flex-wrap items-center justify-between gap-1">
          <Label
            :for="`${idPrefix}-${field}`"
            class="text-xs font-medium text-gray-700"
          >{{ t(`sensitiveContent.${field}`) }}</Label>
          <span class="font-mono text-[10px] tabular-nums text-gray-400">{{
            t("sensitiveContent.bytes", {
              count: utf8Bytes(modelValue[field]),
              max: limits.affix_bytes,
            })
          }}</span>
        </div>
        <Input
          :id="`${idPrefix}-${field}`"
          :model-value="modelValue[field]"
          :placeholder="field === 'prefix' ? defaultPrefix : defaultSuffix"
          autocomplete="off"
          spellcheck="false"
          :aria-invalid="error === 'AFFIX_BYTES'"
          class="h-8 bg-white font-mono text-xs"
          @update:model-value="update(field, $event)"
        />
      </div>
    </div>

    <div class="flex items-center justify-between gap-3">
      <Label
        :for="`${idPrefix}-digest`"
        class="text-xs font-medium text-gray-700"
      >{{ t("sensitiveContent.digestLength") }}</Label>
      <Select
        :model-value="String(modelValue.digest_length)"
        @update:model-value="
          emit('update:modelValue', {
            ...modelValue,
            digest_length: Number($event) as DigestLength,
          })
        "
      >
        <SelectTrigger
          :id="`${idPrefix}-digest`"
          class="h-8 min-h-0 sm:h-8 sm:min-h-0 w-24 rounded-md border-gray-200 bg-white font-mono text-xs shadow-none"
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectGroup>
            <SelectItem
              v-for="length in limits.digest_lengths"
              :key="length"
              :value="String(length)"
              class="font-mono text-xs"
            >
              {{ length }}
            </SelectItem>
          </SelectGroup>
        </SelectContent>
      </Select>
    </div>

    <div class="flex min-w-0 flex-col gap-1.5">
      <div class="flex items-center gap-1 text-xs">
        <span class="font-medium text-gray-700">{{
          t("sensitiveContent.markerFormat")
        }}</span>
        <HelpHint :label="t('sensitiveContent.hashSettings')" class="size-5">
          <div class="flex flex-col gap-2">
            <p>{{ t("sensitiveContent.affixHelp") }}</p>
            <p>{{ t("sensitiveContent.hashHelp") }}</p>
          </div>
        </HelpHint>
      </div>
      <div
        class="rounded-lg border border-gray-200/90 bg-white px-2.5 py-2 font-mono text-[11px] leading-relaxed break-all text-gray-700"
        data-marker-format
      >
        {{ affixes[0]
        }}{{
          t("sensitiveContent.digestPlaceholder", {
            length: modelValue.digest_length,
          })
        }}{{ affixes[1] }}
      </div>
    </div>

    <p
      v-if="error"
      role="alert"
      class="rounded-lg border border-red-200/80 bg-red-50/80 px-2.5 py-2 text-xs text-red-700"
    >
      {{ t(`sensitiveContent.validation.${error}`) }}
    </p>
  </div>
</template>
