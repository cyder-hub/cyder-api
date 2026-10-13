<script setup lang="ts">
import { createInitialRead } from "@/services/initialRead";
import { Loader2,RefreshCw } from "lucide-vue-next";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { selfQueryReason } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { onBeforeRouteLeave } from "vue-router";
import { useMediaQuery } from "@vueuse/core";
import { useAppI18n } from "@/i18n";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Badge } from "@/components/ui/badge";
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
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Textarea } from "@/components/ui/textarea";
import {
  accountVerificationState,
  onAccountScopeChange,
  onAccountVerificationChange,
} from "@/services/accountScope";
import {
  getSelfSensitiveContent,
  previewSelfSensitiveContent,
  saveSelfSensitiveContent,
} from "@/services/selfSensitiveContent";
import type {
  ExactRuleDraft,
  SensitiveAction,
} from "@/services/types/selfSensitiveContent";
import ExactRuleSheet from "./ExactRuleSheet.vue";
import HashConfigEditor from "./HashConfigEditor.vue";
import {
  copyDraft,
  createEphemeralPolicyState,
  resolvePolicySave,
  utf8Bytes,
  validateDraft,
} from "./policyState";

const { t } = useAppI18n();
const desktop = useMediaQuery("(min-width: 768px)");
const failureReason = ref<SelfQueryReason>("UNAVAILABLE");
const session = createEphemeralPolicyState();
const { view, draft, preview } = session;
const loading = ref(true),
  saving = ref(false),
  previewBusy = ref(false),
  readRequired = ref(false);
const error = ref(false),
  message = ref<
    "SAVED" | "CONFLICT" | "UNCERTAIN" | "INVALID" | "READBACK_FAILED" | null
  >(null);
const exactOpen = ref(false),
  exactIndex = ref<number | null>(null),
  previewOpen = ref(false);
const previewText = ref(""),
  previewProvider = ref("all"),
  previewError = ref(false);
let readController: AbortController | null = null,
  saveController: AbortController | null = null,
  previewController: AbortController | null = null;
const dirty = computed(
  () =>
    view.value &&
    draft.value &&
    JSON.stringify(draft.value) !==
      JSON.stringify(copyDraft(view.value.policy)),
);
const draftError = computed(() =>
  view.value && draft.value ? validateDraft(draft.value, view.value) : null,
);
const activeRules = computed(() =>
  draft.value
    ? [...draft.value.presets, ...draft.value.exact_rules].filter(
        (r) => r.enabled,
      ).length
    : 0,
);
const providerOptions = computed(() => {
  if (!view.value || !draft.value) return [];
  const options = view.value.providers.map((p) => ({
    id: p.id,
    name: p.name,
    unavailable: false,
  }));
  for (const id of draft.value.excluded_provider_ids)
    if (!options.some((p) => p.id === id))
      options.push({
        id,
        name: t("sensitiveContent.unavailableProvider", { id }),
        unavailable: true,
      });
  return options;
});
const previewTooLarge = computed(
  () =>
    view.value &&
    utf8Bytes(previewText.value) > view.value.limits.preview_input_bytes,
);

function invalidatePreview(): void {
  previewController?.abort();
  previewController = null;
  session.invalidatePreview();
  previewBusy.value = false;
  previewError.value = false;
}
function closePreview(): void {
  invalidatePreview();
  previewOpen.value = false;
  previewText.value = "";
  previewProvider.value = "all";
}
function clearSensitive(): void {
  readController?.abort();
  saveController?.abort();
  readController = null;
  saveController = null;
  closePreview();
  exactOpen.value = false;
  exactIndex.value = null;
  session.clear();
  saving.value = false;
  loading.value = false;
  error.value = false; failureReason.value = "UNAVAILABLE";
  readRequired.value = false;
  message.value = null;
}
async function load(): Promise<void> {
  if(accountVerificationState().pending||loading.value)return;
  clearSensitive();
  const ticket = session.epoch(),
    controller = new AbortController();
  readController = controller;
  loading.value = true;
  try {
    session.accept(await getSelfSensitiveContent(controller.signal), ticket);
  } catch (failure) {
    if (session.current(ticket) && !controller.signal.aborted) {
      error.value = true; failureReason.value = selfQueryReason(failure);
    }
  } finally {
    if (session.current(ticket)) loading.value = false;
  }
}
async function save(): Promise<void> {
  if (
    !view.value ||
    !draft.value ||
    saving.value ||
    readRequired.value ||
    draftError.value
  )
    return;
  const ticket = session.epoch(),
    controller = new AbortController();
  saveController = controller;
  saving.value = true;
  message.value = null;
  invalidatePreview();
  const result = await resolvePolicySave(view.value.revision, draft.value, {
    save: (revision, value) =>
      saveSelfSensitiveContent(revision, value, controller.signal),
    read: () => getSelfSensitiveContent(controller.signal),
    current: () => session.current(ticket) && !controller.signal.aborted,
  });
  if (!session.current(ticket) || result.kind === "SUPERSEDED") return;
  saving.value = false;
  saveController = null;
  message.value = result.kind;
  if ("view" in result) session.accept(result.view, ticket);
  if (result.kind === "READBACK_FAILED") readRequired.value = true;
}
function editExact(index: number | null): void {
  exactIndex.value = index;
  exactOpen.value = true;
}
function applyExact(rule: ExactRuleDraft, index: number | null): void {
  if (!draft.value || !view.value) return;
  if (index === null) {
    if (draft.value.exact_rules.length >= view.value.limits.exact_rules) return;
    draft.value.exact_rules.push(rule);
  } else draft.value.exact_rules[index] = rule;
}
function savedTarget(rule: ExactRuleDraft): string | null {
  if (rule.replacement.mode === "CUSTOM") return rule.replacement.text;
  const saved = view.value?.policy.exact_rules.find(
    (r) =>
      r.id === rule.id &&
      r.original === rule.original &&
      JSON.stringify(r.replacement) === JSON.stringify(rule.replacement),
  );
  return saved?.final_target ?? null;
}
function toggleProvider(id: number, excluded: boolean): void {
  if (!draft.value) return;
  draft.value.excluded_provider_ids = excluded
    ? [...new Set([...draft.value.excluded_provider_ids, id])].sort(
        (a, b) => a - b,
      )
    : draft.value.excluded_provider_ids.filter((value) => value !== id);
}
async function runPreview(): Promise<void> {
  if (
    !draft.value ||
    !view.value ||
    previewBusy.value ||
    previewTooLarge.value ||
    draftError.value
  )
    return;
  invalidatePreview();
  const ticket = session.previewTicket(),
    controller = new AbortController();
  previewController = controller;
  previewBusy.value = true;
  try {
    session.acceptPreview(
      await previewSelfSensitiveContent(
        previewText.value,
        copyDraft(draft.value),
        previewProvider.value === "all" ? null : Number(previewProvider.value),
        controller.signal,
      ),
      ticket,
    );
  } catch {
    if (!controller.signal.aborted && session.current(ticket.generation))
      previewError.value = true;
  } finally {
    if (!controller.signal.aborted && session.current(ticket.generation))
      previewBusy.value = false;
  }
}
watch(draft, invalidatePreview, { deep: true, flush: "sync" });
watch([previewText, previewProvider], invalidatePreview, { flush: "sync" });
watch(previewOpen, (open) => {
  if (!open) closePreview();
});
const stopScope = onAccountScopeChange(clearSensitive);
const initialRead=createInitialRead(load,()=>accountVerificationState().pending);
const stopVerification = onAccountVerificationChange((state) => {
  if (state.pending) clearSensitive();
  else initialRead();
});
onMounted(() => {
  initialRead();
});
onBeforeRouteLeave(clearSensitive);
onBeforeUnmount(() => {
  stopScope();
  stopVerification();
  clearSensitive();
});
</script>

<template>
  <CrudPageLayout
    data-self-sensitive-content
    :title="t('sensitiveContent.title')"
    :help-label="t('sensitiveContent.help')"
    :loading="loading"
    :error="error ? t('sensitiveContent.loadFailed') : null"
  >
    <template #actions
      ><Button variant="outline" :disabled="loading||saving" @click="load"><Loader2 v-if="loading" class="animate-spin" /><RefreshCw v-else />{{t('common.refresh')}}</Button><Button
        variant="outline"
        data-open-preview
        :disabled="!draft || saving || readRequired || Boolean(draftError)"
        @click="previewOpen = true"
        >{{ t("sensitiveContent.preview") }}</Button
      ><Button
        data-save-policy
        :disabled="!dirty || saving || readRequired || Boolean(draftError)"
        @click="save"
        >{{ t("common.save") }}</Button
      ></template
    >
    <template #help
      ><div class="flex flex-col gap-3 text-sm">
        <p>{{ t("sensitiveContent.scopeHelp") }}</p>
        <p>{{ t("sensitiveContent.artifactHelp") }}</p>
        <p>{{ t("sensitiveContent.hashHelp") }}</p>
        <p>{{ t("sensitiveContent.customAmbiguity") }}</p>
      </div></template
    >
    <template #loading
      ><p class="py-12 text-sm text-muted-foreground">
        {{ t("common.loading") }}
      </p></template
    >
    <template #error><SelfErrorNotice context="query" :reason="failureReason" :title="t('sensitiveContent.loadFailed')" retry-read @retry="load" /></template>
    <div v-if="view && draft" class="flex flex-col gap-5">
      <div class="flex flex-wrap items-center gap-3 text-sm">
        <Badge :variant="activeRules ? 'secondary' : 'outline'">{{
          t(
            activeRules
              ? "sensitiveContent.active"
              : "sensitiveContent.disabled",
          )
        }}</Badge>
        <p class="text-xs text-muted-foreground" data-policy-revision>
          {{ t("sensitiveContent.revision", { revision: view.revision }) }}
        </p>
        <p v-if="dirty" class="text-xs text-muted-foreground">
          {{ t("sensitiveContent.unsaved") }}
        </p>
      </div>
      <div
        v-if="message"
        role="status"
        class="flex flex-col items-start gap-2 text-sm"
        data-policy-message
      >
        <p>{{ t(`sensitiveContent.messages.${message}`) }}</p>
        <Button v-if="readRequired" variant="outline" @click="load">{{
          t("common.retry")
        }}</Button>
      </div>
      <p v-if="draftError" role="alert" class="text-sm text-destructive">
        {{ t(`sensitiveContent.validation.${draftError}`) }}
      </p>
      <fieldset :disabled="saving || readRequired" class="min-w-0">
        <Tabs default-value="presets" class="flex flex-col gap-5">
          <TabsList class="grid w-full grid-cols-3 sm:w-fit"
            ><TabsTrigger value="presets">{{
              t("sensitiveContent.presets")
            }}</TabsTrigger
            ><TabsTrigger value="exact">{{
              t("sensitiveContent.exactRules")
            }}</TabsTrigger
            ><TabsTrigger value="providers">{{
              t("sensitiveContent.providers")
            }}</TabsTrigger></TabsList
          >
          <TabsContent value="presets" class="flex flex-col gap-3">
            <p class="text-xs text-muted-foreground">
              {{ t("sensitiveContent.presetsHelp") }}
            </p>
            <div
              v-for="rule in draft.presets"
              :key="rule.rule_id"
              class="flex flex-col gap-3 border-b border-border py-4 sm:flex-row sm:items-start sm:justify-between"
            >
              <div class="flex min-w-0 flex-col gap-2">
                <div class="flex items-center gap-2">
                  <Checkbox
                    :id="`preset-${rule.rule_id}`"
                    :model-value="rule.enabled"
                    @update:model-value="rule.enabled = $event === true"
                  /><Label :for="`preset-${rule.rule_id}`">{{
                    t(`sensitiveContent.presetNames.${rule.rule_id}`)
                  }}</Label>
                </div>
                <p class="text-xs text-muted-foreground">
                  {{ t(`sensitiveContent.presetFormats.${rule.rule_id}`) }}
                </p>
              </div>
              <div class="flex shrink-0 flex-wrap items-center gap-2">
                <Select
                  :model-value="rule.action"
                  @update:model-value="rule.action = $event as SensitiveAction"
                  ><SelectTrigger
                    class="w-36"
                    :aria-label="t('sensitiveContent.action')"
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
                ><Popover
                  ><PopoverTrigger as-child
                    ><Button variant="outline">{{
                      t("sensitiveContent.hashSettings")
                    }}</Button></PopoverTrigger
                  ><PopoverContent
                    class="max-h-[70dvh] w-[min(28rem,calc(100vw-2rem))] overflow-y-auto"
                    ><HashConfigEditor
                      v-model="rule.hash"
                      :limits="view.limits"
                      :default-prefix="
                        view.catalog.find((p) => p.rule_id === rule.rule_id)!
                          .default_prefix
                      "
                      :default-suffix="view.limits.default_suffix"
                      :id-prefix="rule.rule_id" /></PopoverContent
                ></Popover>
              </div>
            </div>
          </TabsContent>
          <TabsContent value="exact" class="flex flex-col gap-4">
            <div class="flex flex-wrap items-center justify-between gap-3">
              <p class="text-sm">
                {{
                  t("sensitiveContent.capacity", {
                    count: draft.exact_rules.length,
                    max: view.limits.exact_rules,
                  })
                }}
              </p>
              <Button
                variant="outline"
                data-add-exact
                :disabled="draft.exact_rules.length >= view.limits.exact_rules"
                @click="editExact(null)"
                >{{ t("sensitiveContent.addExact") }}</Button
              >
            </div>
            <p
              v-if="!draft.exact_rules.length"
              class="py-10 text-center text-sm text-muted-foreground"
            >
              {{ t("sensitiveContent.empty") }}
            </p>
            <div
              v-else
              class="hidden overflow-hidden rounded-lg border border-border md:block"
            >
              <Table
                ><TableHeader
                  ><TableRow
                    ><TableHead>{{ t("sensitiveContent.original") }}</TableHead
                    ><TableHead>{{ t("sensitiveContent.target") }}</TableHead
                    ><TableHead>{{ t("sensitiveContent.action") }}</TableHead
                    ><TableHead>{{ t("sensitiveContent.enabled") }}</TableHead
                    ><TableHead /></TableRow></TableHeader
                ><TableBody
                  ><TableRow
                    v-for="(rule, at) in draft.exact_rules"
                    :key="rule.id ?? at"
                    ><TableCell
                      class="max-w-64 whitespace-pre-wrap break-all font-mono text-xs"
                      >{{ rule.original }}</TableCell
                    ><TableCell
                      class="max-w-64 whitespace-pre-wrap break-all font-mono text-xs"
                      >{{
                        savedTarget(rule) ??
                        t("sensitiveContent.targetAfterSave")
                      }}</TableCell
                    ><TableCell>{{
                      t(`sensitiveContent.actions.${rule.action}`)
                    }}</TableCell
                    ><TableCell
                      ><Checkbox
                        :model-value="rule.enabled"
                        :aria-label="t('sensitiveContent.enabled')"
                        @update:model-value="
                          rule.enabled = $event === true
                        " /></TableCell
                    ><TableCell class="text-right"
                      ><Button
                        variant="ghost"
                        size="sm"
                        @click="editExact(at)"
                        >{{ t("common.edit") }}</Button
                      ><Button
                        variant="ghost"
                        size="sm"
                        class="text-destructive"
                        @click="draft.exact_rules.splice(at, 1)"
                        >{{ t("common.delete") }}</Button
                      ></TableCell
                    ></TableRow
                  ></TableBody
                ></Table
              >
            </div>
            <div class="flex flex-col gap-4 md:hidden">
              <div
                v-for="(rule, at) in draft.exact_rules"
                :key="rule.id ?? at"
                class="flex flex-col gap-3 border-b border-border pb-4"
              >
                <dl class="flex flex-col gap-2">
                  <div>
                    <dt class="text-xs text-muted-foreground">
                      {{ t("sensitiveContent.original") }}
                    </dt>
                    <dd class="whitespace-pre-wrap break-all font-mono text-xs">
                      {{ rule.original }}
                    </dd>
                  </div>
                  <div>
                    <dt class="text-xs text-muted-foreground">
                      {{ t("sensitiveContent.target") }}
                    </dt>
                    <dd class="whitespace-pre-wrap break-all font-mono text-xs">
                      {{
                        savedTarget(rule) ??
                        t("sensitiveContent.targetAfterSave")
                      }}
                    </dd>
                  </div>
                </dl>
                <div class="flex flex-wrap items-center gap-3">
                  <Badge variant="secondary">{{
                    t(`sensitiveContent.actions.${rule.action}`)
                  }}</Badge
                  ><Checkbox
                    :id="`mobile-exact-${at}`"
                    :model-value="rule.enabled"
                    @update:model-value="rule.enabled = $event === true"
                  /><Label :for="`mobile-exact-${at}`">{{
                    t("sensitiveContent.enabled")
                  }}</Label
                  ><Button variant="ghost" size="sm" @click="editExact(at)">{{
                    t("common.edit")
                  }}</Button
                  ><Button
                    variant="ghost"
                    size="sm"
                    class="text-destructive"
                    @click="draft.exact_rules.splice(at, 1)"
                    >{{ t("common.delete") }}</Button
                  >
                </div>
              </div>
            </div>
            <ul
              v-if="!dirty && view.warnings.length"
              class="flex flex-col gap-1 text-xs text-muted-foreground"
            >
              <li v-for="(warning, at) in view.warnings" :key="at">
                {{ t(`sensitiveContent.warnings.${warning.code}`) }}
              </li>
            </ul>
          </TabsContent>
          <TabsContent value="providers" class="flex flex-col gap-4"
            ><p class="text-sm text-muted-foreground">
              {{ t("sensitiveContent.providerHelp") }}
            </p>
            <p
              v-if="!providerOptions.length"
              class="py-10 text-center text-sm text-muted-foreground"
            >
              {{ t("sensitiveContent.noProviders") }}
            </p>
            <div
              v-for="provider in providerOptions"
              :key="provider.id"
              class="flex items-center gap-3 border-b border-border py-3"
            >
              <Checkbox
                :id="`exclude-provider-${provider.id}`"
                :model-value="draft.excluded_provider_ids.includes(provider.id)"
                :disabled="
                  provider.unavailable &&
                  !draft.excluded_provider_ids.includes(provider.id)
                "
                @update:model-value="
                  toggleProvider(provider.id, $event === true)
                "
              /><Label :for="`exclude-provider-${provider.id}`">{{
                provider.name
              }}</Label>
            </div></TabsContent
          >
        </Tabs>
      </fieldset>
    </div>
    <template #modals>
      <ExactRuleSheet
        v-if="view && draft"
        v-model:open="exactOpen"
        :rules="draft.exact_rules"
        :index="exactIndex"
        :limits="view.limits"
        @apply="applyExact"
      />
      <Drawer
        :open="previewOpen"
        :direction="desktop ? 'right' : 'bottom'"
        @update:open="previewOpen = $event"
        ><DrawerContent
          class="max-h-[92dvh] md:h-full md:max-h-none md:max-w-2xl"
          data-sensitive-preview
          ><DrawerHeader
            ><DrawerTitle>{{
              t("sensitiveContent.preview")
            }}</DrawerTitle></DrawerHeader
          >
          <form
            v-if="previewOpen && view"
            class="flex min-h-0 flex-1 flex-col"
            @submit.prevent="runPreview"
          >
            <div
              class="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto px-4 py-4 sm:px-6"
            >
              <p class="text-xs text-muted-foreground">
                {{ t("sensitiveContent.previewHelp") }}
              </p>
              <div class="flex flex-col gap-1.5">
                <Label for="sensitive-preview-text">{{
                  t("sensitiveContent.previewText")
                }}</Label
                ><Textarea
                  id="sensitive-preview-text"
                  v-model="previewText"
                  autocomplete="off"
                  spellcheck="false"
                  :aria-invalid="Boolean(previewTooLarge)"
                  class="min-h-32 font-mono"
                />
                <p class="text-xs text-muted-foreground">
                  {{
                    t("sensitiveContent.bytes", {
                      count: utf8Bytes(previewText),
                      max: view.limits.preview_input_bytes,
                    })
                  }}
                </p>
              </div>
              <div class="flex flex-col gap-1.5">
                <Label for="sensitive-preview-provider">{{
                  t("sensitiveContent.previewProvider")
                }}</Label
                ><Select v-model="previewProvider"
                  ><SelectTrigger id="sensitive-preview-provider" class="w-full"
                    ><SelectValue /></SelectTrigger
                  ><SelectContent
                    ><SelectGroup
                      ><SelectItem value="all">{{
                        t("sensitiveContent.includedProvider")
                      }}</SelectItem
                      ><SelectItem
                        v-for="provider in providerOptions"
                        :key="provider.id"
                        :value="String(provider.id)"
                        >{{ provider.name }}</SelectItem
                      ></SelectGroup
                    ></SelectContent
                  ></Select
                >
              </div>
              <p
                v-if="previewTooLarge || previewError"
                role="alert"
                class="text-sm text-destructive"
              >
                {{
                  t(
                    previewTooLarge
                      ? "sensitiveContent.previewTooLarge"
                      : "sensitiveContent.previewFailed",
                  )
                }}
              </p>
              <div
                v-if="preview"
                class="flex flex-col gap-4"
                data-preview-result
              >
                <Badge variant="secondary" class="self-start">{{
                  t(`sensitiveContent.outcomes.${preview.outcome}`)
                }}</Badge>
                <p class="text-xs text-muted-foreground">
                  {{
                    t("sensitiveContent.previewCounts", {
                      candidates: preview.candidates,
                      replacements: preview.replacements,
                      mappings: preview.mappings,
                      restorations: preview.restorations,
                    })
                  }}
                </p>
                <template v-if="preview.result_text !== null"
                  ><div class="flex flex-col gap-1.5">
                    <Label for="sensitive-preview-result">{{
                      t("sensitiveContent.sentText")
                    }}</Label
                    ><Textarea
                      id="sensitive-preview-result"
                      :model-value="preview.result_text"
                      readonly
                      autocomplete="off"
                      spellcheck="false"
                      class="min-h-28 font-mono"
                    />
                  </div>
                  <div class="flex flex-col gap-1.5">
                    <Label for="sensitive-preview-restored">{{
                      t("sensitiveContent.restoredText")
                    }}</Label
                    ><Textarea
                      id="sensitive-preview-restored"
                      :model-value="preview.restored_text ?? ''"
                      readonly
                      autocomplete="off"
                      spellcheck="false"
                      class="font-mono"
                    /></div
                ></template>
                <ul
                  v-if="preview.rules.length"
                  class="flex flex-col gap-2 text-xs"
                >
                  <li v-for="(rule, at) in preview.rules" :key="at">
                    <span>{{
                      rule.rule_id.kind === "PRESET"
                        ? t(`sensitiveContent.presetNames.${rule.rule_id.id}`)
                        : t("sensitiveContent.exactNumber", { number: at + 1 })
                    }}</span>
                    · {{ t(`sensitiveContent.actions.${rule.action}`) }} ·
                    {{
                      t("sensitiveContent.ruleCounts", {
                        candidates: rule.candidates,
                        replacements: rule.replacements,
                      })
                    }}<span
                      v-if="rule.rule_id.kind === 'EXACT'"
                      class="mt-1 block break-all font-mono text-muted-foreground"
                      >{{ rule.rule_id.id }}</span
                    >
                  </li>
                </ul>
                <ul
                  v-if="preview.warnings.length"
                  class="flex flex-col gap-1 text-xs text-muted-foreground"
                >
                  <li v-for="(warning, at) in preview.warnings" :key="at">
                    {{ t(`sensitiveContent.warnings.${warning.code}`) }}
                  </li>
                </ul>
              </div>
              <p class="text-xs text-muted-foreground">
                {{ t("sensitiveContent.customAmbiguity") }}
              </p>
              <p class="text-xs text-muted-foreground">
                {{ t("sensitiveContent.scopeHelp") }}
              </p>
            </div>
            <DrawerFooter
              class="shrink-0 border-t border-border sm:flex-row sm:justify-end"
              ><Button type="button" variant="ghost" @click="closePreview">{{
                t("common.close")
              }}</Button
              ><Button
                type="submit"
                data-run-preview
                :disabled="
                  previewBusy || Boolean(previewTooLarge) || Boolean(draftError)
                "
                >{{ t("sensitiveContent.runPreview") }}</Button
              ></DrawerFooter
            >
          </form></DrawerContent
        ></Drawer
      >
    </template>
  </CrudPageLayout>
</template>
