<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { createInitialRead } from "@/services/initialRead";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { selfQueryReason } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { onBeforeRouteLeave } from "vue-router";
import { useAppI18n } from "@/i18n";
import { Undo2, SlidersHorizontal, X } from "lucide-vue-next";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Switch } from "@/components/ui/switch";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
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
const providerSearch = ref("");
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
const visibleMessage = computed(() =>
  message.value === "SAVED" && dirty.value ? null : message.value,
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
const filteredProviders = computed(() => {
  const search = providerSearch.value.trim().toLocaleLowerCase();
  return providerOptions.value.length > 8 && search
    ? providerOptions.value.filter((provider) =>
        provider.name.toLocaleLowerCase().includes(search),
      )
    : providerOptions.value;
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
  error.value = false;
  failureReason.value = "UNAVAILABLE";
  readRequired.value = false;
  message.value = null;
  providerSearch.value = "";
}
function discardChanges(): void {
  if (!view.value || saving.value || readRequired.value) return;
  closePreview();
  exactOpen.value = false;
  exactIndex.value = null;
  draft.value = copyDraft(view.value.policy);
  message.value = null;
}
async function load(): Promise<void> {
  if (
    accountVerificationState().pending ||
    accountVerificationState().failed ||
    readController
  )
    return;
  clearSensitive();
  const ticket = session.epoch(),
    controller = new AbortController();
  readController = controller;
  loading.value = true;
  try {
    session.accept(await getSelfSensitiveContent(controller.signal), ticket);
  } catch (failure) {
    if (session.current(ticket) && !controller.signal.aborted) {
      error.value = true;
      failureReason.value = selfQueryReason(failure);
    }
  } finally {
    if (readController === controller) {
      readController = null;
      loading.value = false;
    }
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
const initialRead = createInitialRead(
  load,
  () => accountVerificationState().pending,
);
const stopVerification = onAccountVerificationChange((state) => {
  if (state.pending || state.failed) clearSensitive();
  else {
    initialRead();
    if (!view.value && !error.value) void load();
  }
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
    :loading="loading"
    :error="error ? t('sensitiveContent.loadFailed') : null"
    header-class="min-h-9"
  >
    <template #actions>
      <div
        class="mr-auto flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 text-xs"
        data-policy-state
      >
        <span v-if="draft" class="hidden font-medium sm:inline">{{
          activeRules
            ? t("sensitiveContent.enabledCount", { count: activeRules })
            : t("sensitiveContent.disabled")
        }}</span>
        <span v-if="dirty" class="text-muted-foreground">{{
          t("sensitiveContent.unsaved")
        }}</span>
        <HelpHint :label="t('sensitiveContent.help')" class="size-5"
          ><div class="flex flex-col gap-2">
            <p>{{ t("sensitiveContent.saveTogether") }}</p>
            <p>{{ t("sensitiveContent.scopeHelp") }}</p>
            <p>{{ t("sensitiveContent.artifactHelp") }}</p>
          </div></HelpHint
        >
      </div>
      <Button
        variant="ghost"
        size="icon"
        class="size-8"
        :disabled="!dirty || saving || readRequired"
        :aria-label="t('sensitiveContent.discard')"
        data-discard-policy
        @click="discardChanges"
        ><Undo2
      /></Button>
      <Button
        variant="outline"
        size="sm"
        data-open-preview
        :disabled="!draft || saving || readRequired || Boolean(draftError)"
        @click="previewOpen = true"
        >{{ t("sensitiveContent.preview") }}</Button
      >
      <Button
        size="sm"
        data-save-policy
        :disabled="!dirty || saving || readRequired || Boolean(draftError)"
        @click="save"
        >{{ t(saving ? "common.saving" : "sensitiveContent.saveAll") }}</Button
      >
    </template>
    <template #loading
      ><div class="flex flex-col gap-3">
        <Skeleton v-for="row in 5" :key="row" class="h-10 w-full" /></div
    ></template>
    <template #error
      ><SelfErrorNotice
        context="query"
        :reason="failureReason"
        :title="t('sensitiveContent.loadFailed')"
        retry-read
        @retry="load"
    /></template>
    <div v-if="view && draft" class="flex min-w-0 flex-col gap-5">
      <div
        v-if="visibleMessage"
        :role="visibleMessage === 'SAVED' ? 'status' : 'alert'"
        class="flex flex-wrap items-center gap-2 text-xs"
        data-policy-message
      >
        <span>{{ t(`sensitiveContent.messageTitles.${visibleMessage}`) }}</span>
        <HelpHint
          v-if="visibleMessage !== 'SAVED'"
          :label="t(`sensitiveContent.messageTitles.${visibleMessage}`)"
          :content="t(`sensitiveContent.messages.${visibleMessage}`)"
          class="size-5"
        />
        <Button v-if="readRequired" variant="outline" size="sm" @click="load">{{
          t("common.retry")
        }}</Button>
      </div>
      <p v-if="draftError" role="alert" class="text-sm text-destructive">
        {{ t(`sensitiveContent.validation.${draftError}`) }}
      </p>
      <fieldset
        :disabled="saving || readRequired"
        class="flex min-w-0 flex-col gap-6"
      >
        <div
          class="grid min-w-0 items-start gap-6 lg:grid-cols-[minmax(0,3fr)_minmax(16rem,2fr)]"
          data-sensitive-configuration
        >
          <section class="min-w-0" data-sensitive-preset-list>
            <div class="mb-2 flex items-center gap-1">
              <h2 class="text-sm font-semibold">
                {{ t("sensitiveContent.presets") }}
              </h2>
              <HelpHint
                :label="t('sensitiveContent.presets')"
                :content="t('sensitiveContent.presetsHelp')"
                class="size-5"
              />
            </div>
            <ul class="divide-y divide-border">
              <li
                v-for="rule in draft.presets"
                :key="rule.rule_id"
                class="flex min-w-0 items-center justify-between gap-2 py-2"
                :data-sensitive-preset="rule.rule_id"
              >
                <div class="flex min-w-0 items-center gap-2">
                  <Switch
                    :id="`preset-${rule.rule_id}`"
                    :model-value="rule.enabled"
                    @update:model-value="rule.enabled = $event"
                  />
                  <Label
                    :for="`preset-${rule.rule_id}`"
                    class="min-w-0 text-xs leading-5 sm:text-sm"
                    >{{
                      t(`sensitiveContent.presetNames.${rule.rule_id}`)
                    }}</Label
                  >
                  <HelpHint
                    :label="t(`sensitiveContent.presetNames.${rule.rule_id}`)"
                    :content="
                      t(`sensitiveContent.presetFormats.${rule.rule_id}`)
                    "
                    class="size-5"
                  />
                </div>
                <div class="flex shrink-0 items-center gap-1">
                  <Select
                    :model-value="rule.action"
                    @update:model-value="
                      rule.action = $event as SensitiveAction
                    "
                    ><SelectTrigger
                      class="h-8 w-24 text-xs sm:w-28"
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
                  >
                  <Popover
                    ><PopoverTrigger as-child
                      ><Button
                        variant="ghost"
                        size="icon"
                        class="size-8 text-muted-foreground"
                        :disabled="rule.action === 'BLOCK'"
                        :aria-label="`${t('sensitiveContent.hashSettings')} · ${t(`sensitiveContent.presetNames.${rule.rule_id}`)}`"
                        data-preset-settings
                        ><SlidersHorizontal /></Button></PopoverTrigger
                    ><PopoverContent
                      class="max-h-[70dvh] w-[min(24rem,calc(100vw-2rem))] overflow-y-auto p-3"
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
              </li>
            </ul>
          </section>
          <section class="min-w-0" data-sensitive-provider-list>
            <div class="mb-2 flex flex-wrap items-center gap-1">
              <h2 class="text-sm font-semibold">
                {{ t("sensitiveContent.providers") }}
              </h2>
              <span class="ml-1 text-xs tabular-nums text-muted-foreground"
                >{{ draft.excluded_provider_ids.length }} /
                {{ providerOptions.length }}</span
              ><HelpHint
                :label="t('sensitiveContent.providers')"
                :content="t('sensitiveContent.providerHelp')"
                class="size-5"
              />
            </div>
            <div v-if="providerOptions.length > 8" class="relative mb-2">
              <Input
                v-model="providerSearch"
                :placeholder="t('sensitiveContent.searchProviders')"
                :aria-label="t('sensitiveContent.searchProviders')"
                class="h-8 pr-8 text-xs"
              /><Button
                v-if="providerSearch"
                variant="ghost"
                size="icon"
                class="absolute top-0 right-0 size-8"
                :aria-label="t('common.clear')"
                @click="providerSearch = ''"
                ><X
              /></Button>
            </div>
            <p
              v-if="!providerOptions.length"
              class="py-3 text-xs text-muted-foreground"
            >
              {{ t("sensitiveContent.noProviders") }}
            </p>
            <p
              v-else-if="!filteredProviders.length"
              class="py-3 text-xs text-muted-foreground"
            >
              {{ t("common.noData") }}
            </p>
            <div
              v-else
              class="grid grid-cols-1 gap-x-4 sm:grid-cols-2 lg:grid-cols-1 xl:grid-cols-2"
            >
              <div
                v-for="provider in filteredProviders"
                :key="provider.id"
                class="flex min-w-0 items-center gap-2 py-2"
              >
                <Checkbox
                  :id="`exclude-provider-${provider.id}`"
                  :model-value="
                    draft.excluded_provider_ids.includes(provider.id)
                  "
                  :disabled="
                    provider.unavailable &&
                    !draft.excluded_provider_ids.includes(provider.id)
                  "
                  @update:model-value="
                    toggleProvider(provider.id, $event === true)
                  "
                />
                <Label
                  :for="`exclude-provider-${provider.id}`"
                  class="min-w-0 break-words text-xs leading-5 sm:text-sm"
                  >{{ provider.name }}</Label
                >
              </div>
            </div>
          </section>
        </div>
        <section
          class="min-w-0 border-t border-border pt-4"
          data-sensitive-exact-list
        >
          <div class="mb-2 flex flex-wrap items-center justify-between gap-2">
            <div class="flex items-center gap-2">
              <h2 class="text-sm font-semibold">
                {{ t("sensitiveContent.exactRules") }}
              </h2>
              <span class="text-xs tabular-nums text-muted-foreground"
                >{{ draft.exact_rules.length }} /
                {{ view.limits.exact_rules }}</span
              ><HelpHint
                v-if="!dirty && view.warnings.length"
                :label="t('sensitiveContent.ruleWarnings')"
                class="size-5"
                ><ul class="flex flex-col gap-1">
                  <li v-for="(warning, at) in view.warnings" :key="at">
                    {{ t(`sensitiveContent.warnings.${warning.code}`) }}
                  </li>
                </ul></HelpHint
              >
            </div>
            <Button
              variant="outline"
              size="sm"
              data-add-exact
              :disabled="draft.exact_rules.length >= view.limits.exact_rules"
              @click="editExact(null)"
              >{{ t("sensitiveContent.addExact") }}</Button
            >
          </div>
          <p
            v-if="!draft.exact_rules.length"
            class="py-5 text-center text-xs text-muted-foreground"
          >
            {{ t("sensitiveContent.empty") }}
          </p>
          <template v-else>
            <Table
              class="hidden text-xs md:table"
              container-class="hidden md:block"
              ><TableHeader
                ><TableRow
                  ><TableHead>{{ t("sensitiveContent.original") }}</TableHead
                  ><TableHead>{{ t("sensitiveContent.target") }}</TableHead
                  ><TableHead>{{ t("sensitiveContent.action") }}</TableHead
                  ><TableHead>{{ t("sensitiveContent.enabled") }}</TableHead
                  ><TableHead class="text-right">{{
                    t("common.actions")
                  }}</TableHead></TableRow
                ></TableHeader
              ><TableBody>
                <TableRow
                  v-for="(rule, at) in draft.exact_rules"
                  :key="rule.id ?? at"
                  data-sensitive-exact-row
                  ><TableCell
                    class="max-w-64 whitespace-pre-wrap break-all font-mono"
                    >{{ rule.original }}</TableCell
                  ><TableCell
                    class="max-w-64 whitespace-pre-wrap break-all font-mono"
                    >{{
                      rule.action === "BLOCK"
                        ? "/"
                        : (savedTarget(rule) ??
                          t("sensitiveContent.targetAfterSave"))
                    }}</TableCell
                  ><TableCell>{{
                    t(`sensitiveContent.actions.${rule.action}`)
                  }}</TableCell
                  ><TableCell
                    ><Switch
                      :model-value="rule.enabled"
                      :aria-label="t('sensitiveContent.enabled')"
                      @update:model-value="rule.enabled = $event" /></TableCell
                  ><TableCell
                    ><div class="flex justify-end gap-1">
                      <Button
                        variant="ghost"
                        size="sm"
                        @click="editExact(at)"
                        >{{ t("common.edit") }}</Button
                      ><Button
                        variant="ghost"
                        size="sm"
                        class="text-muted-foreground hover:text-destructive"
                        @click="draft.exact_rules.splice(at, 1)"
                        >{{ t("common.delete") }}</Button
                      >
                    </div></TableCell
                  ></TableRow
                >
              </TableBody></Table
            >
            <ul class="divide-y divide-border md:hidden">
              <li
                v-for="(rule, at) in draft.exact_rules"
                :key="rule.id ?? at"
                class="flex flex-col gap-2 py-3"
                data-sensitive-exact-mobile
              >
                <div class="flex items-start justify-between gap-3">
                  <p
                    class="min-w-0 whitespace-pre-wrap break-all font-mono text-xs"
                  >
                    {{ rule.original }}
                  </p>
                  <Switch
                    :model-value="rule.enabled"
                    :aria-label="t('sensitiveContent.enabled')"
                    @update:model-value="rule.enabled = $event"
                  />
                </div>
                <p
                  v-if="rule.action === 'REPLACE'"
                  class="whitespace-pre-wrap break-all font-mono text-xs text-muted-foreground"
                >
                  {{
                    savedTarget(rule) ?? t("sensitiveContent.targetAfterSave")
                  }}
                </p>
                <div class="flex items-center justify-between gap-3">
                  <span class="text-xs text-muted-foreground">{{
                    t(`sensitiveContent.actions.${rule.action}`)
                  }}</span>
                  <div class="flex gap-1">
                    <Button variant="ghost" size="sm" @click="editExact(at)">{{
                      t("common.edit")
                    }}</Button
                    ><Button
                      variant="ghost"
                      size="sm"
                      class="text-muted-foreground hover:text-destructive"
                      @click="draft.exact_rules.splice(at, 1)"
                      >{{ t("common.delete") }}</Button
                    >
                  </div>
                </div>
              </li>
            </ul>
          </template>
        </section>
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
      <Dialog :open="previewOpen" @update:open="previewOpen = $event">
        <DialogContent
          class="h-[min(42rem,calc(100dvh-2rem))] min-w-0 overflow-hidden shadow-none sm:max-w-3xl"
          data-sensitive-preview
        >
          <DialogHeader
            ><DialogTitle class="flex items-center gap-1"
              >{{ t("sensitiveContent.preview")
              }}<HelpHint :label="t('sensitiveContent.preview')"
                ><div class="flex flex-col gap-2">
                  <p>{{ t("sensitiveContent.previewHelp") }}</p>
                  <p>{{ t("sensitiveContent.customAmbiguity") }}</p>
                </div></HelpHint
              ></DialogTitle
            ></DialogHeader
          >
          <form
            v-if="previewOpen && view"
            class="flex min-h-0 flex-1 flex-col"
            @submit.prevent="runPreview"
          >
            <div class="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto">
              <div class="flex flex-col gap-1.5">
                <div class="flex flex-wrap items-center justify-between gap-2">
                  <Label for="sensitive-preview-text">{{
                    t("sensitiveContent.previewText")
                  }}</Label
                  ><span class="text-xs text-muted-foreground">{{
                    t("sensitiveContent.bytes", {
                      count: utf8Bytes(previewText),
                      max: view.limits.preview_input_bytes,
                    })
                  }}</span>
                </div>
                <Textarea
                  id="sensitive-preview-text"
                  v-model="previewText"
                  autocomplete="off"
                  spellcheck="false"
                  :aria-invalid="Boolean(previewTooLarge)"
                  class="min-h-24 font-mono"
                />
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
                class="flex flex-col gap-3"
                data-preview-result
              >
                <div class="flex flex-wrap items-center gap-2">
                  <Badge variant="secondary">{{
                    t(`sensitiveContent.outcomes.${preview.outcome}`)
                  }}</Badge
                  ><span class="text-xs text-muted-foreground">{{
                    t("sensitiveContent.previewCounts", {
                      candidates: preview.candidates,
                      replacements: preview.replacements,
                      mappings: preview.mappings,
                      restorations: preview.restorations,
                    })
                  }}</span>
                </div>
                <div
                  v-if="preview.result_text !== null"
                  class="grid grid-cols-1 gap-3 sm:grid-cols-2"
                >
                  <div class="flex min-w-0 flex-col gap-1.5">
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
                  <div class="flex min-w-0 flex-col gap-1.5">
                    <Label for="sensitive-preview-restored">{{
                      t("sensitiveContent.restoredText")
                    }}</Label
                    ><Textarea
                      id="sensitive-preview-restored"
                      :model-value="preview.restored_text ?? ''"
                      readonly
                      autocomplete="off"
                      spellcheck="false"
                      class="min-h-28 font-mono"
                    />
                  </div>
                </div>
                <div
                  v-if="preview.rules.length || preview.warnings.length"
                  class="flex items-center gap-1 text-xs text-muted-foreground"
                >
                  <HelpHint :label="t('sensitiveContent.ruleWarnings')"
                    ><ul class="flex flex-col gap-1">
                      <li v-for="(rule, at) in preview.rules" :key="at">
                        {{
                          rule.rule_id.kind === "PRESET"
                            ? t(
                                `sensitiveContent.presetNames.${rule.rule_id.id}`,
                              )
                            : t("sensitiveContent.exactNumber", {
                                number: at + 1,
                              })
                        }}
                        · {{ t(`sensitiveContent.actions.${rule.action}`) }} ·
                        {{
                          t("sensitiveContent.ruleCounts", {
                            candidates: rule.candidates,
                            replacements: rule.replacements,
                          })
                        }}
                      </li>
                      <li
                        v-for="(warning, at) in preview.warnings"
                        :key="`warning-${at}`"
                      >
                        {{ t(`sensitiveContent.warnings.${warning.code}`) }}
                      </li>
                    </ul></HelpHint
                  >
                </div>
              </div>
            </div>
            <DialogFooter
              class="shrink-0 flex-row justify-end border-t border-border pt-3"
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
              ></DialogFooter
            >
          </form>
        </DialogContent>
      </Dialog>
    </template>
  </CrudPageLayout>
</template>
