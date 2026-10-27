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
  <div class="flex flex-col gap-3">
    <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
      <div
        v-for="field in ['prefix', 'suffix'] as const"
        :key="field"
        class="flex min-w-0 flex-col gap-1.5"
      >
        <div class="flex flex-wrap items-center justify-between gap-1">
          <Label :for="`${idPrefix}-${field}`">{{
            t(`sensitiveContent.${field}`)
          }}</Label
          ><span class="text-[10px] text-muted-foreground">{{
            t("sensitiveContent.bytes", {
              count: utf8Bytes(modelValue[field]),
              max: limits.affix_bytes,
            })
          }}</span>
        </div>
        <Input
          :id="`${idPrefix}-${field}`"
          :model-value="modelValue[field]"
          autocomplete="off"
          spellcheck="false"
          :aria-invalid="error === 'AFFIX_BYTES'"
          class="h-8 text-xs"
          @update:model-value="update(field, $event)"
        />
      </div>
    </div>
    <div class="flex items-center justify-between gap-3">
      <Label :for="`${idPrefix}-digest`">{{
        t("sensitiveContent.digestLength")
      }}</Label
      ><Select
        :model-value="String(modelValue.digest_length)"
        @update:model-value="
          emit('update:modelValue', {
            ...modelValue,
            digest_length: Number($event) as DigestLength,
          })
        "
        ><SelectTrigger :id="`${idPrefix}-digest`" class="h-8 w-24 text-xs"
          ><SelectValue /></SelectTrigger
        ><SelectContent
          ><SelectGroup
            ><SelectItem
              v-for="length in limits.digest_lengths"
              :key="length"
              :value="String(length)"
              >{{ length }}</SelectItem
            ></SelectGroup
          ></SelectContent
        ></Select
      >
    </div>
    <div class="flex min-w-0 flex-col gap-1">
      <div class="flex items-center gap-1 text-xs">
        <span class="font-medium">{{ t("sensitiveContent.markerFormat") }}</span
        ><HelpHint :label="t('sensitiveContent.hashSettings')" class="size-5"
          ><div class="flex flex-col gap-2">
            <p>{{ t("sensitiveContent.affixHelp") }}</p>
            <p>{{ t("sensitiveContent.hashHelp") }}</p>
          </div></HelpHint
        >
      </div>
      <p
        class="break-all font-mono text-xs text-muted-foreground"
        data-marker-format
      >
        {{ affixes[0]
        }}{{
          t("sensitiveContent.digestPlaceholder", {
            length: modelValue.digest_length,
          })
        }}{{ affixes[1] }}
      </p>
    </div>
    <p v-if="error" role="alert" class="text-xs text-destructive">
      {{ t(`sensitiveContent.validation.${error}`) }}
    </p>
  </div>
</template>
