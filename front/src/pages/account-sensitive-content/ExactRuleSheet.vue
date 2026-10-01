<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useMediaQuery } from "@vueuse/core";
import { useAppI18n } from "@/i18n";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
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
const error = computed(() =>
  rule.value
    ? validateExact(rule.value, props.rules, props.index ?? -1, props.limits)
    : null,
);
const warnings = computed(() => {
  if (!rule.value) return [];
  const original: { field: "original" | "customText"; code: WarningCode }[] =
    textWarnings(rule.value.original).map((code) => ({
      field: "original",
      code,
    }));
  if (rule.value.replacement.mode === "CUSTOM") {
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
  if (!rule.value || error.value) return;
  emit(
    "apply",
    { ...rule.value, replacement: { ...rule.value.replacement } },
    props.index,
  );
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
          class="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto px-4 py-4 sm:px-6"
        >
          <div class="flex flex-col gap-1.5">
            <Label for="sensitive-original">{{
              t("sensitiveContent.original")
            }}</Label
            ><Textarea
              id="sensitive-original"
              v-model="rule.original"
              autocomplete="off"
              spellcheck="false"
              :aria-invalid="error !== null"
              class="min-h-28 font-mono"
            />
            <p class="text-xs text-muted-foreground">
              {{
                t("sensitiveContent.bytes", {
                  count: utf8Bytes(rule.original),
                  max: limits.exact_text_bytes,
                })
              }}
            </p>
          </div>
          <div class="flex items-center gap-2">
            <Checkbox
              id="sensitive-exact-enabled"
              :model-value="rule.enabled"
              @update:model-value="rule.enabled = $event === true"
            /><Label for="sensitive-exact-enabled">{{
              t("sensitiveContent.enabled")
            }}</Label>
          </div>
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
          <div class="flex flex-col gap-1.5">
            <Label for="sensitive-exact-mode">{{
              t("sensitiveContent.mode")
            }}</Label
            ><Select
              :model-value="rule.replacement.mode"
              @update:model-value="changeMode"
              ><SelectTrigger id="sensitive-exact-mode" class="w-full"
                ><SelectValue /></SelectTrigger
              ><SelectContent
                ><SelectGroup
                  ><SelectItem value="HASH">{{
                    t("sensitiveContent.modes.HASH")
                  }}</SelectItem
                  ><SelectItem value="CUSTOM">{{
                    t("sensitiveContent.modes.CUSTOM")
                  }}</SelectItem></SelectGroup
                ></SelectContent
              ></Select
            >
          </div>
          <template v-if="rule.replacement.mode === 'CUSTOM'"
            ><div class="flex flex-col gap-1.5">
              <Label for="sensitive-custom">{{
                t("sensitiveContent.customText")
              }}</Label
              ><Textarea
                id="sensitive-custom"
                v-model="rule.replacement.text"
                autocomplete="off"
                spellcheck="false"
                :aria-invalid="
                  error === 'TARGET_BYTES' ||
                  error === 'SHORT_ASCII' ||
                  error === 'EMPTY'
                "
                class="font-mono"
              />
              <p class="text-xs text-muted-foreground">
                {{
                  t("sensitiveContent.bytes", {
                    count: utf8Bytes(rule.replacement.text),
                    max: limits.target_bytes,
                  })
                }}
              </p>
            </div>
            <p class="text-xs text-muted-foreground">
              {{ t("sensitiveContent.customAmbiguity") }}
            </p></template
          >
          <HashConfigEditor
            v-else
            :model-value="rule.replacement"
            :limits="limits"
            :default-prefix="limits.exact_default_prefix"
            :default-suffix="limits.default_suffix"
            id-prefix="sensitive-exact"
            @update:model-value="rule.replacement = { mode: 'HASH', ...$event }"
          />
          <ul
            v-if="warnings.length"
            class="flex flex-col gap-1 text-xs text-muted-foreground"
            data-sensitive-warnings
          >
            <li v-for="(warning, at) in warnings" :key="at">
              {{ t(`sensitiveContent.${warning.field}`) }}:
              {{ t(`sensitiveContent.warnings.${warning.code}`) }}
            </li>
          </ul>
          <p v-if="error" role="alert" class="text-sm text-destructive">
            {{ t(`sensitiveContent.validation.${error}`) }}
          </p>
        </div>
        <DrawerFooter
          class="shrink-0 border-t border-border sm:flex-row sm:justify-end"
          ><Button
            type="button"
            variant="ghost"
            @click="emit('update:open', false)"
            >{{ t("common.cancel") }}</Button
          ><Button type="submit" data-apply-exact :disabled="error !== null">{{
            t("sensitiveContent.applyDraft")
          }}</Button></DrawerFooter
        >
      </form>
    </DrawerContent>
  </Drawer>
</template>
