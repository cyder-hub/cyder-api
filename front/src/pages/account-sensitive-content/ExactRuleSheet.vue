<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useMediaQuery } from "@vueuse/core";
import { useAppI18n } from "@/i18n";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import HelpHint from "@/components/HelpHint.vue";
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import {
  Drawer,
  DrawerContent,
  DrawerFooter,
  DrawerHeader,
  DrawerTitle,
} from "@/components/ui/drawer";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Textarea } from "@/components/ui/textarea";
import type {
  ExactRuleDraft,
  SensitiveAction,
  SensitiveLimits,
  WarningCode,
} from "@/services/types/selfSensitiveContent";
import HashConfigEditor from "./HashConfigEditor.vue";
import {
  defaultHash,
  newExactRule,
  textWarnings,
  utf8Bytes,
  validateExact,
} from "./policyState";

const props = defineProps<{
  open: boolean;
  rules: ExactRuleDraft[];
  index: number | null;
  limits: SensitiveLimits;
}>();
const emit = defineEmits<{
  "update:open": [value: boolean];
  apply: [rule: ExactRuleDraft, index: number | null];
}>();
const { t } = useAppI18n();
const desktop = useMediaQuery("(min-width: 768px)");
const rule = ref<ExactRuleDraft | null>(null);
const appliedRule = computed<ExactRuleDraft | null>(() => {
  if (!rule.value) return null;
  const value = { ...rule.value, replacement: { ...rule.value.replacement } };
  // Keep existing settings; only an invalid hidden replacement needs a default.
  if (
    value.action === "BLOCK" &&
    validateExact(value, props.rules, props.index ?? -1, props.limits)
  ) {
    value.replacement = { mode: "HASH", ...defaultHash() };
  }
  return value;
});
const error = computed(() =>
  appliedRule.value
    ? validateExact(
        appliedRule.value,
        props.rules,
        props.index ?? -1,
        props.limits,
      )
    : null,
);
const warnings = computed(() => {
  if (!rule.value) return [];
  const original: { field: "original" | "customText"; code: WarningCode }[] =
    textWarnings(rule.value.original).map((code) => ({
      field: "original",
      code,
    }));
  if (
    rule.value.action === "REPLACE" &&
    rule.value.replacement.mode === "CUSTOM"
  ) {
    original.push(
      ...textWarnings(rule.value.replacement.text).map((code) => ({
        field: "customText" as const,
        code,
      })),
    );
    if (
      rule.value.original &&
      rule.value.replacement.text.includes(rule.value.original)
    )
      original.push({ field: "customText", code: "TARGET_CONTAINS_ORIGINAL" });
  }
  return original;
});
function changeMode(mode: unknown): void {
  if (!rule.value) return;
  rule.value.replacement =
    mode === "CUSTOM"
      ? { mode: "CUSTOM", text: "" }
      : { mode: "HASH", ...defaultHash() };
}
function apply(): void {
  if (!appliedRule.value || error.value) return;
  emit("apply", appliedRule.value, props.index);
  emit("update:open", false);
}
watch(
  [() => props.open, () => props.index],
  ([open]) => {
    const source = props.index === null ? null : props.rules[props.index];
    rule.value = open
      ? source
        ? { ...source, replacement: { ...source.replacement } }
        : newExactRule()
      : null;
  },
  { immediate: true },
);
// Closing clears immediately; opening waits for the selected index and open
// props to finish updating in the same parent render.
watch(
  () => props.open,
  (open) => {
    if (!open) rule.value = null;
  },
  { flush: "sync" },
);
</script>

<template>
  <Drawer
    :open="open"
    :direction="desktop ? 'right' : 'bottom'"
    @update:open="emit('update:open', $event)"
  >
    <DrawerContent
      class="max-h-[92dvh] md:h-full md:max-h-none md:max-w-xl"
      data-exact-rule-sheet
    >
      <DrawerHeader
        ><DrawerTitle>{{
          t(
            index === null
              ? "sensitiveContent.addExact"
              : "sensitiveContent.editExact",
          )
        }}</DrawerTitle></DrawerHeader
      >
      <form
        v-if="rule"
        class="flex min-h-0 flex-1 flex-col"
        @submit.prevent="apply"
      >
        <div
          class="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-4 py-3 sm:px-6"
        >
          <div class="flex flex-col gap-1.5">
            <div class="flex flex-wrap items-center justify-between gap-2">
              <Label for="sensitive-original">{{
                t("sensitiveContent.original")
              }}</Label
              ><span class="text-xs text-muted-foreground">{{
                t("sensitiveContent.bytes", {
                  count: utf8Bytes(rule.original),
                  max: limits.exact_text_bytes,
                })
              }}</span>
            </div>
            <Textarea
              id="sensitive-original"
              v-model="rule.original"
              autocomplete="off"
              spellcheck="false"
              :aria-invalid="Boolean(rule.original) && error !== null"
              class="min-h-20 font-mono"
            />
          </div>
          <div class="grid grid-cols-[minmax(0,1fr)_auto] items-end gap-4">
            <div class="flex flex-col gap-1.5">
              <Label for="sensitive-exact-action">{{
                t("sensitiveContent.action")
              }}</Label
              ><Select
                :model-value="rule.action"
                @update:model-value="rule.action = $event as SensitiveAction"
                ><SelectTrigger id="sensitive-exact-action" class="w-full"
                  ><SelectValue /></SelectTrigger
                ><SelectContent
                  ><SelectGroup
                    ><SelectItem value="REPLACE">{{
                      t("sensitiveContent.actions.REPLACE")
                    }}</SelectItem
                    ><SelectItem value="BLOCK">{{
                      t("sensitiveContent.actions.BLOCK")
                    }}</SelectItem></SelectGroup
                  ></SelectContent
                ></Select
              >
            </div>
            <div class="flex h-10 items-center gap-2 sm:h-9">
              <Switch
                id="sensitive-exact-enabled"
                :model-value="rule.enabled"
                @update:model-value="rule.enabled = $event"
              /><Label for="sensitive-exact-enabled">{{
                t("sensitiveContent.enabled")
              }}</Label>
            </div>
          </div>
          <div v-if="rule.action === 'REPLACE'" class="flex flex-col gap-4">
            <div class="flex flex-col gap-2">
              <Label id="sensitive-exact-mode">{{
                t("sensitiveContent.mode")
              }}</Label
              ><RadioGroup
                :model-value="rule.replacement.mode"
                orientation="horizontal"
                class="flex flex-wrap gap-x-5 gap-y-2"
                aria-labelledby="sensitive-exact-mode"
                data-sensitive-replacement-mode
                @update:model-value="changeMode"
                ><label
                  v-for="mode in ['HASH', 'CUSTOM'] as const"
                  :key="mode"
                  class="flex cursor-pointer items-center gap-2 text-sm"
                  ><RadioGroupItem :value="mode" />{{
                    t(`sensitiveContent.modes.${mode}`)
                  }}</label
                ></RadioGroup
              >
            </div>
            <div
              v-if="rule.replacement.mode === 'CUSTOM'"
              class="flex flex-col gap-1.5"
            >
              <div class="flex flex-wrap items-center justify-between gap-1">
                <div class="flex items-center gap-1">
                  <Label for="sensitive-custom">{{
                    t("sensitiveContent.customText")
                  }}</Label
                  ><HelpHint
                    :label="t('sensitiveContent.customText')"
                    :content="t('sensitiveContent.customAmbiguity')"
                    class="size-5"
                  />
                </div>
                <span class="text-xs text-muted-foreground">{{
                  t("sensitiveContent.bytes", {
                    count: utf8Bytes(rule.replacement.text),
                    max: limits.target_bytes,
                  })
                }}</span>
              </div>
              <Textarea
                id="sensitive-custom"
                v-model="rule.replacement.text"
                autocomplete="off"
                spellcheck="false"
                :aria-invalid="
                  error === 'TARGET_BYTES' ||
                  error === 'SHORT_ASCII' ||
                  error === 'EMPTY'
                "
                class="min-h-20 font-mono"
              />
            </div>
            <HashConfigEditor
              v-else
              :model-value="rule.replacement"
              :limits="limits"
              :default-prefix="limits.exact_default_prefix"
              :default-suffix="limits.default_suffix"
              id-prefix="sensitive-exact"
              @update:model-value="
                rule.replacement = { mode: 'HASH', ...$event }
              "
            />
          </div>
          <HelpHint
            v-if="warnings.length"
            :label="t('sensitiveContent.ruleWarnings')"
            data-sensitive-warnings
            ><ul class="flex flex-col gap-1 text-xs">
              <li v-for="(warning, at) in warnings" :key="at">
                {{ t(`sensitiveContent.${warning.field}`) }}:
                {{ t(`sensitiveContent.warnings.${warning.code}`) }}
              </li>
            </ul></HelpHint
          >
          <p
            v-if="error && (rule.original || index !== null)"
            role="alert"
            class="text-sm text-destructive"
          >
            {{ t(`sensitiveContent.validation.${error}`) }}
          </p>
        </div>
        <DrawerFooter
          class="shrink-0 flex-row justify-end border-t border-border"
          ><Button
            type="button"
            variant="ghost"
            @click="emit('update:open', false)"
            >{{ t("common.cancel") }}</Button
          ><Button type="submit" data-apply-exact :disabled="error !== null">{{
            t(
              index === null
                ? "sensitiveContent.addToList"
                : "sensitiveContent.confirmEdit",
            )
          }}</Button></DrawerFooter
        >
      </form>
    </DrawerContent>
  </Drawer>
</template>
