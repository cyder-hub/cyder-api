<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useMediaQuery } from "@vueuse/core";
import { useAppI18n } from "@/i18n";
import { AlertCircle, AlertTriangle } from "lucide-vue-next";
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
      class="max-h-[92dvh] bg-white md:h-full md:max-h-none md:max-w-lg"
      data-exact-rule-sheet
    >
      <DrawerHeader class="border-b border-gray-100 px-5 py-4 text-left">
        <DrawerTitle class="text-base font-semibold text-gray-900">{{
          t(
            index === null
              ? "sensitiveContent.addExact"
              : "sensitiveContent.editExact",
          )
        }}</DrawerTitle>
      </DrawerHeader>
      <form
        v-if="rule"
        class="flex min-h-0 flex-1 flex-col"
        @submit.prevent="apply"
      >
        <div
          class="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-5 py-4"
        >
          <div class="flex flex-col gap-1.5">
            <div class="flex flex-wrap items-center justify-between gap-2">
              <Label
                for="sensitive-original"
                class="text-xs font-medium text-gray-700"
              >{{ t("sensitiveContent.original") }}</Label>
              <span
                class="rounded bg-gray-100 px-1.5 py-0.5 font-mono text-[11px] tabular-nums text-gray-500"
              >{{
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
              class="min-h-24 resize-y bg-white font-mono text-xs leading-relaxed"
            />
          </div>

          <div
            class="grid grid-cols-[minmax(0,1fr)_auto] items-end gap-4 rounded-xl border border-gray-200/80 bg-gray-50/50 p-3.5"
          >
            <div class="flex flex-col gap-1.5">
              <Label
                for="sensitive-exact-action"
                class="text-xs font-medium text-gray-700"
              >{{ t("sensitiveContent.action") }}</Label>
              <Select
                :model-value="rule.action"
                @update:model-value="rule.action = $event as SensitiveAction"
              >
                <SelectTrigger
                  id="sensitive-exact-action"
                  class="h-9 min-h-0 sm:h-9 sm:min-h-0 w-full rounded-lg border-gray-200 bg-white text-xs shadow-none"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectGroup>
                    <SelectItem value="REPLACE">{{
                      t("sensitiveContent.actions.REPLACE")
                    }}</SelectItem>
                    <SelectItem value="BLOCK">{{
                      t("sensitiveContent.actions.BLOCK")
                    }}</SelectItem>
                  </SelectGroup>
                </SelectContent>
              </Select>
            </div>
            <div class="flex h-9 items-center gap-2">
              <Switch
                id="sensitive-exact-enabled"
                :model-value="rule.enabled"
                @update:model-value="rule.enabled = $event"
              />
              <Label
                for="sensitive-exact-enabled"
                class="cursor-pointer text-xs font-medium text-gray-700"
              >{{ t("sensitiveContent.enabled") }}</Label>
            </div>
          </div>

          <div v-if="rule.action === 'REPLACE'" class="flex flex-col gap-4">
            <div class="flex flex-col gap-2">
              <Label
                id="sensitive-exact-mode"
                class="text-xs font-medium text-gray-700"
              >{{ t("sensitiveContent.mode") }}</Label>
              <RadioGroup
                :model-value="rule.replacement.mode"
                orientation="horizontal"
                class="grid grid-cols-1 gap-2 sm:grid-cols-2"
                aria-labelledby="sensitive-exact-mode"
                data-sensitive-replacement-mode
                @update:model-value="changeMode"
              >
                <label
                  v-for="mode in ['HASH', 'CUSTOM'] as const"
                  :key="mode"
                  class="flex cursor-pointer items-center gap-2.5 rounded-lg border px-3 py-2.5 text-xs font-medium transition-colors"
                  :class="
                    rule.replacement.mode === mode
                      ? 'border-gray-900 bg-gray-50/90 text-gray-900'
                      : 'border-gray-200 bg-white text-gray-600 hover:border-gray-300 hover:text-gray-900'
                  "
                >
                  <RadioGroupItem :value="mode" />
                  <span>{{ t(`sensitiveContent.modes.${mode}`) }}</span>
                </label>
              </RadioGroup>
            </div>

            <div
              v-if="rule.replacement.mode === 'CUSTOM'"
              class="flex flex-col gap-1.5"
            >
              <div class="flex flex-wrap items-center justify-between gap-1">
                <div class="flex items-center gap-1">
                  <Label
                    for="sensitive-custom"
                    class="text-xs font-medium text-gray-700"
                  >{{ t("sensitiveContent.customText") }}</Label>
                  <HelpHint
                    :label="t('sensitiveContent.customText')"
                    :content="t('sensitiveContent.customAmbiguity')"
                    class="size-5"
                  />
                </div>
                <span
                  class="rounded bg-gray-100 px-1.5 py-0.5 font-mono text-[11px] tabular-nums text-gray-500"
                >{{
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
                class="min-h-24 resize-y bg-white font-mono text-xs leading-relaxed"
              />
            </div>

            <div
              v-else
              class="rounded-xl border border-gray-200/80 bg-gray-50/40 p-3.5"
            >
              <HashConfigEditor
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
          </div>

          <div
            v-if="warnings.length"
            class="flex items-start gap-2.5 rounded-lg border border-amber-200/80 bg-amber-50/70 px-3 py-2.5 text-xs text-amber-900"
            data-sensitive-warnings
          >
            <AlertTriangle
              class="mt-0.5 size-3.5 shrink-0 text-amber-600"
              aria-hidden="true"
            />
            <ul class="flex flex-col gap-1 leading-relaxed">
              <li v-for="(warning, at) in warnings" :key="at">
                <span class="font-medium">{{
                  t(`sensitiveContent.${warning.field}`)
                }}:</span>
                {{ t(`sensitiveContent.warnings.${warning.code}`) }}
              </li>
            </ul>
          </div>

          <div
            v-if="error && (rule.original || index !== null)"
            role="alert"
            class="flex items-start gap-2 rounded-lg border border-red-200/80 bg-red-50/80 px-3 py-2.5 text-xs text-red-700"
          >
            <AlertCircle
              class="mt-0.5 size-3.5 shrink-0 text-red-600"
              aria-hidden="true"
            />
            <span>{{ t(`sensitiveContent.validation.${error}`) }}</span>
          </div>
        </div>

        <DrawerFooter
          class="shrink-0 flex-row justify-end gap-2 border-t border-gray-100 bg-gray-50/60 px-5 py-3.5"
        >
          <Button
            type="button"
            variant="ghost"
            size="sm"
            class="h-9 min-h-0 sm:h-9 sm:min-h-0 px-3 text-xs text-gray-600 hover:bg-gray-100 hover:text-gray-900"
            @click="emit('update:open', false)"
          >{{ t("common.cancel") }}</Button>
          <Button
            type="submit"
            size="sm"
            data-apply-exact
            class="h-9 min-h-0 sm:h-9 sm:min-h-0 rounded-lg bg-gray-900 px-4 text-xs font-medium text-white shadow-none hover:bg-gray-800"
            :disabled="error !== null"
          >{{
            t(
              index === null
                ? "sensitiveContent.addToList"
                : "sensitiveContent.confirmEdit",
            )
          }}</Button>
        </DrawerFooter>
      </form>
    </DrawerContent>
  </Drawer>
</template>
