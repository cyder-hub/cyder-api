<script setup lang="ts">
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
  <div class="flex flex-col gap-4">
    <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
      <div class="flex flex-col gap-1.5">
        <Label :for="`${idPrefix}-prefix`">{{
          t("sensitiveContent.prefix")
        }}</Label
        ><Input
          :id="`${idPrefix}-prefix`"
          :model-value="modelValue.prefix"
          autocomplete="off"
          spellcheck="false"
          :aria-invalid="error === 'AFFIX_BYTES'"
          @update:model-value="update('prefix', $event)"
        />
        <p class="text-xs text-muted-foreground">
          {{
            t("sensitiveContent.bytes", {
              count: utf8Bytes(modelValue.prefix),
              max: limits.affix_bytes,
            })
          }}
        </p>
      </div>
      <div class="flex flex-col gap-1.5">
        <Label :for="`${idPrefix}-suffix`">{{
          t("sensitiveContent.suffix")
        }}</Label
        ><Input
          :id="`${idPrefix}-suffix`"
          :model-value="modelValue.suffix"
          autocomplete="off"
          spellcheck="false"
          :aria-invalid="error === 'AFFIX_BYTES'"
          @update:model-value="update('suffix', $event)"
        />
        <p class="text-xs text-muted-foreground">
          {{
            t("sensitiveContent.bytes", {
              count: utf8Bytes(modelValue.suffix),
              max: limits.affix_bytes,
            })
          }}
        </p>
      </div>
    </div>
    <div class="flex flex-col gap-1.5">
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
        ><SelectTrigger :id="`${idPrefix}-digest`" class="w-full"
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
    <p class="text-xs text-muted-foreground">
      {{ t("sensitiveContent.affixHelp") }}
    </p>
    <div class="flex flex-col gap-1">
      <p class="text-xs font-medium">
        {{ t("sensitiveContent.markerFormat") }}
      </p>
      <p class="break-all font-mono text-xs" data-marker-format>
        {{ affixes[0]
        }}{{
          t("sensitiveContent.digestPlaceholder", {
            length: modelValue.digest_length,
          })
        }}{{ affixes[1] }}
      </p>
    </div>
    <p class="text-xs text-muted-foreground">
      {{ t("sensitiveContent.hashHelp") }}
    </p>
    <p v-if="error" role="alert" class="text-sm text-destructive">
      {{ t(`sensitiveContent.validation.${error}`) }}
    </p>
  </div>
</template>
