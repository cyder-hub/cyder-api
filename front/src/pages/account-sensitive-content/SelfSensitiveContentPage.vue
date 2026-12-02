<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { createInitialRead } from "@/services/initialRead";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { selfQueryReason } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { onBeforeRouteLeave } from "vue-router";
import { useAppI18n } from "@/i18n";
import {
  AlertCircle,
  AlertTriangle,
  ArrowRight,
  Check,
  CheckCircle2,
  Eye,
  Pencil,
  Play,
  Plus,
  Search,
  Shield,
  ShieldOff,
  SlidersHorizontal,
  TextSearch,
  Trash2,
  Undo2,
  X,
} from "lucide-vue-next";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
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
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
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
  HashConfig,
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
const enabledPresetCount = computed(() =>
  draft.value ? draft.value.presets.filter((r) => r.enabled).length : 0,
);
function hasCustomHash(hash: HashConfig): boolean {
  return hash.prefix !== "" || hash.suffix !== "" || hash.digest_length !== 16;
}
function previewOutcomeBadgeClass(outcome: string): string {
  if (outcome === "REPLACED") {
    return "border-emerald-200/80 bg-emerald-50 text-emerald-700";
  }
  if (outcome === "BLOCKED") {
    return "border-red-200/80 bg-red-50 text-red-700";
  }
  if (outcome === "PROVIDER_EXCLUDED") {
    return "border-amber-200/80 bg-amber-50 text-amber-700";
  }
  return "border-gray-200/80 bg-gray-100 text-gray-600";
}
function previewOutcomeDotClass(outcome: string): string {
  if (outcome === "REPLACED") return "bg-emerald-500";
  if (outcome === "BLOCKED") return "bg-red-500";
  if (outcome === "PROVIDER_EXCLUDED") return "bg-amber-500";
  return "bg-gray-400";
}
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
    :loading="loading && !view"
    :error="error ? t('sensitiveContent.loadFailed') : null"
    header-class="min-h-9"
  >
    <template #actions>
      <div
        class="mr-auto flex min-w-0 flex-wrap items-center gap-2 text-xs"
        data-policy-state
      >
        <template v-if="loading && !draft">
          <Skeleton class="h-6 w-28 rounded-full" />
        </template>
        <template v-else-if="draft">
          <span
            class="hidden sm:inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-xs font-medium"
            :class="
              activeRules > 0
                ? 'border-emerald-200/80 bg-emerald-50 text-emerald-700'
                : 'border-gray-200/80 bg-gray-100 text-gray-600'
            "
          >
            <span
              class="size-1.5 rounded-full"
              :class="activeRules > 0 ? 'bg-emerald-500' : 'bg-gray-400'"
              aria-hidden="true"
            />
            <span>{{
              activeRules
                ? t("sensitiveContent.enabledCount", { count: activeRules })
                : t("sensitiveContent.disabled")
            }}</span>
          </span>
          <span
            v-if="dirty"
            class="inline-flex items-center gap-1 rounded-full border border-amber-200/80 bg-amber-50 px-2 py-0.5 text-[11px] font-medium text-amber-700 sm:gap-1.5 sm:px-2.5 sm:text-xs"
          >
            <span class="size-1.5 rounded-full bg-amber-500" aria-hidden="true" />
            <span>{{ t("sensitiveContent.unsaved") }}</span>
          </span>
        </template>
        <HelpHint :label="t('sensitiveContent.help')" class="size-5">
          <div class="flex flex-col gap-2">
            <p>{{ t("sensitiveContent.saveTogether") }}</p>
            <p>{{ t("sensitiveContent.scopeHelp") }}</p>
            <p>{{ t("sensitiveContent.artifactHelp") }}</p>
          </div>
        </HelpHint>
      </div>

      <Tooltip>
        <TooltipTrigger as-child>
          <span class="inline-flex">
            <Button
              variant="outline"
              size="icon"
              class="size-8 min-h-0 sm:size-9 sm:min-h-0 rounded-lg border-gray-200 bg-white text-gray-600 shadow-none hover:bg-gray-50 hover:text-gray-900 disabled:border-gray-100 disabled:bg-gray-50/70 disabled:text-gray-300"
              :disabled="!dirty || saving || readRequired"
              :aria-label="t('sensitiveContent.discard')"
              data-discard-policy
              @click="discardChanges"
            >
              <Undo2 class="size-3.5 sm:size-4" aria-hidden="true" />
            </Button>
          </span>
        </TooltipTrigger>
        <TooltipContent side="bottom">
          {{ t("sensitiveContent.discard") }}
        </TooltipContent>
      </Tooltip>

      <Button
        variant="outline"
        size="sm"
        class="h-8 min-h-0 sm:h-9 sm:min-h-0 gap-1 sm:gap-1.5 rounded-lg border-gray-200 bg-white px-2.5 sm:px-3 text-xs font-medium text-gray-800 shadow-none hover:bg-gray-50"
        data-open-preview
        :disabled="!draft || saving || readRequired || Boolean(draftError)"
        @click="previewOpen = true"
      >
        <Eye class="hidden size-3.5 text-gray-500 sm:inline" aria-hidden="true" />
        <span>{{ t("sensitiveContent.preview") }}</span>
      </Button>

      <Button
        size="sm"
        class="h-8 min-h-0 sm:h-9 sm:min-h-0 gap-1 sm:gap-1.5 rounded-lg bg-gray-900 px-2.5 sm:px-3.5 text-xs font-medium text-white shadow-none hover:bg-gray-800 disabled:border disabled:border-gray-200/80 disabled:bg-gray-100 disabled:text-gray-400 disabled:opacity-100"
        data-save-policy
        :disabled="!dirty || saving || readRequired || Boolean(draftError)"
        @click="save"
      >
        <Check class="hidden size-3.5 sm:inline" aria-hidden="true" />
        <span>{{ t(saving ? "common.saving" : "sensitiveContent.saveAll") }}</span>
      </Button>
    </template>

    <template #loading>
      <div class="flex min-w-0 flex-col gap-5">
        <div
          class="grid min-w-0 items-start gap-5 lg:grid-cols-[minmax(0,3fr)_minmax(17rem,2fr)]"
        >
          <div class="overflow-hidden rounded-xl border border-gray-200 bg-white">
            <div
              class="flex items-center justify-between border-b border-gray-100 bg-gray-50/60 px-4 py-3"
            >
              <Skeleton class="h-4 w-28" />
              <Skeleton class="h-5 w-10 rounded-full" />
            </div>
            <div class="divide-y divide-gray-100">
              <div
                v-for="row in 7"
                :key="row"
                class="flex items-center justify-between gap-3 px-4 py-3"
              >
                <div class="flex min-w-0 flex-1 items-center gap-3">
                  <Skeleton class="h-5 w-9 shrink-0 rounded-full" />
                  <div class="min-w-0 flex-1 space-y-1.5">
                    <Skeleton class="h-3.5 w-32" />
                    <Skeleton class="h-3 w-48 max-w-full" />
                  </div>
                </div>
                <div class="flex shrink-0 items-center gap-1.5">
                  <Skeleton class="h-8 w-24 rounded-lg" />
                  <Skeleton class="size-8 rounded-lg" />
                </div>
              </div>
            </div>
          </div>

          <div class="overflow-hidden rounded-xl border border-gray-200 bg-white">
            <div
              class="flex items-center justify-between border-b border-gray-100 bg-gray-50/60 px-4 py-3"
            >
              <Skeleton class="h-4 w-32" />
              <Skeleton class="h-5 w-10 rounded-full" />
            </div>
            <div class="space-y-2 p-3.5">
              <Skeleton v-for="row in 3" :key="row" class="h-10 w-full rounded-lg" />
            </div>
          </div>
        </div>

        <div class="overflow-hidden rounded-xl border border-gray-200 bg-white">
          <div
            class="flex items-center justify-between border-b border-gray-100 bg-gray-50/60 px-4 py-3"
          >
            <Skeleton class="h-4 w-28" />
            <Skeleton class="h-8 w-28 rounded-lg" />
          </div>
          <div class="space-y-2.5 p-4">
            <Skeleton v-for="row in 3" :key="row" class="h-9 w-full rounded-lg" />
          </div>
        </div>
      </div>
    </template>

    <template #error>
      <SelfErrorNotice
        context="query"
        :reason="failureReason"
        :title="t('sensitiveContent.loadFailed')"
        retry-read
        @retry="load"
      />
    </template>

    <div v-if="view && draft" class="flex min-w-0 flex-col gap-5">
      <div
        v-if="visibleMessage"
        :role="visibleMessage === 'SAVED' ? 'status' : 'alert'"
        class="flex flex-wrap items-center gap-2 rounded-lg border px-3.5 py-2 text-xs font-medium"
        :class="
          visibleMessage === 'SAVED'
            ? 'border-emerald-200/80 bg-emerald-50/70 text-emerald-800'
            : visibleMessage === 'CONFLICT' || visibleMessage === 'UNCERTAIN'
              ? 'border-amber-200/80 bg-amber-50/80 text-amber-800'
              : 'border-red-200/80 bg-red-50/80 text-red-700'
        "
        data-policy-message
      >
        <CheckCircle2
          v-if="visibleMessage === 'SAVED'"
          class="size-3.5 shrink-0 text-emerald-600"
          aria-hidden="true"
        />
        <AlertTriangle
          v-else-if="
            visibleMessage === 'CONFLICT' || visibleMessage === 'UNCERTAIN'
          "
          class="size-3.5 shrink-0 text-amber-600"
          aria-hidden="true"
        />
        <AlertCircle
          v-else
          class="size-3.5 shrink-0 text-red-600"
          aria-hidden="true"
        />
        <span>{{ t(`sensitiveContent.messageTitles.${visibleMessage}`) }}</span>
        <HelpHint
          v-if="visibleMessage !== 'SAVED'"
          :label="t(`sensitiveContent.messageTitles.${visibleMessage}`)"
          :content="t(`sensitiveContent.messages.${visibleMessage}`)"
          class="size-5"
        />
        <Button
          v-if="readRequired"
          variant="outline"
          size="sm"
          class="ml-auto h-7 min-h-0 sm:h-7 sm:min-h-0 rounded-md border-red-200 bg-white px-2.5 text-xs text-red-700 shadow-none hover:bg-red-50"
          @click="load"
        >{{ t("common.retry") }}</Button>
      </div>

      <div
        v-if="draftError"
        role="alert"
        class="flex items-center gap-2 rounded-lg border border-red-200/80 bg-red-50/80 px-3.5 py-2 text-xs font-medium text-red-700"
      >
        <AlertCircle class="size-3.5 shrink-0 text-red-600" aria-hidden="true" />
        <span>{{ t(`sensitiveContent.validation.${draftError}`) }}</span>
      </div>

      <fieldset
        :disabled="saving || readRequired"
        class="flex min-w-0 flex-col gap-5 transition-opacity duration-150"
        :class="saving && 'opacity-70'"
      >
        <div
          class="grid min-w-0 items-start gap-5 lg:grid-cols-[minmax(0,3fr)_minmax(17rem,2fr)]"
          data-sensitive-configuration
        >
          <!-- Built-in Rules Card -->
          <section
            class="min-w-0 overflow-hidden rounded-xl border border-gray-200 bg-white"
            data-sensitive-preset-list
          >
            <div
              class="flex items-center justify-between gap-2 border-b border-gray-100 bg-gray-50/60 px-4 py-3"
            >
              <div class="flex items-center gap-1.5">
                <Shield class="size-4 text-gray-500" aria-hidden="true" />
                <h2 class="text-sm font-semibold text-gray-900">
                  {{ t("sensitiveContent.presets") }}
                </h2>
                <HelpHint
                  :label="t('sensitiveContent.presets')"
                  :content="t('sensitiveContent.presetsHelp')"
                  class="size-5"
                />
              </div>
              <span
                class="rounded-full border border-gray-200/80 bg-white px-2 py-0.5 text-[11px] font-medium tabular-nums text-gray-600"
              >{{ enabledPresetCount }} / {{ draft.presets.length }}</span>
            </div>

            <ul class="divide-y divide-gray-100">
              <li
                v-for="rule in draft.presets"
                :key="rule.rule_id"
                class="flex min-w-0 items-center justify-between gap-3 px-4 py-3 transition-colors hover:bg-gray-50/60"
                :data-sensitive-preset="rule.rule_id"
              >
                <div class="flex min-w-0 flex-1 items-center gap-3">
                  <Switch
                    :id="`preset-${rule.rule_id}`"
                    :model-value="rule.enabled"
                    class="shrink-0"
                    @update:model-value="rule.enabled = $event"
                  />
                  <div class="min-w-0 flex-1">
                    <Label
                      :for="`preset-${rule.rule_id}`"
                      class="block cursor-pointer text-[13px] font-medium leading-snug"
                      :class="rule.enabled ? 'text-gray-900' : 'text-gray-700'"
                    >{{ t(`sensitiveContent.presetNames.${rule.rule_id}`) }}</Label>
                    <p class="mt-0.5 text-[11px] leading-snug text-gray-500">
                      {{ t(`sensitiveContent.presetFormats.${rule.rule_id}`) }}
                    </p>
                  </div>
                </div>

                <div class="flex shrink-0 items-center gap-1.5">
                  <Select
                    :model-value="rule.action"
                    @update:model-value="
                      rule.action = $event as SensitiveAction
                    "
                  >
                    <SelectTrigger
                      class="h-8 min-h-0 sm:h-8 sm:min-h-0 w-[6.25rem] rounded-lg border-gray-200 bg-white px-2.5 text-xs shadow-none sm:w-[6.75rem]"
                      :class="
                        rule.action === 'BLOCK' &&
                        'border-red-200/80 bg-red-50/40 text-red-700'
                      "
                      :aria-label="t('sensitiveContent.action')"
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

                  <Tooltip>
                    <TooltipTrigger as-child>
                      <span class="inline-flex">
                        <Popover>
                          <PopoverTrigger as-child>
                            <Button
                              variant="outline"
                              size="icon"
                              class="relative size-8 min-h-0 sm:size-8 sm:min-h-0 rounded-lg border-gray-200 bg-white text-gray-500 shadow-none hover:bg-gray-50 hover:text-gray-900 disabled:border-gray-100 disabled:bg-gray-50 disabled:text-gray-300"
                              :disabled="rule.action === 'BLOCK'"
                              :aria-label="`${t('sensitiveContent.hashSettings')} · ${t(`sensitiveContent.presetNames.${rule.rule_id}`)}`"
                              data-preset-settings
                            >
                              <SlidersHorizontal
                                class="size-3.5"
                                aria-hidden="true"
                              />
                              <span
                                v-if="
                                  rule.action !== 'BLOCK' &&
                                  hasCustomHash(rule.hash)
                                "
                                class="absolute top-1 right-1 size-1.5 rounded-full bg-gray-900"
                                aria-hidden="true"
                              />
                            </Button>
                          </PopoverTrigger>
                          <PopoverContent
                            align="end"
                            class="max-h-[70dvh] w-[min(23rem,calc(100vw-2rem))] overflow-y-auto rounded-xl border-gray-200 bg-white p-0 shadow-md"
                          >
                            <div
                              class="border-b border-gray-100 bg-gray-50/60 px-3.5 py-2.5"
                            >
                              <p class="text-xs font-semibold text-gray-900">
                                {{ t("sensitiveContent.hashSettings") }}
                              </p>
                              <p class="mt-0.5 text-[11px] text-gray-500">
                                {{
                                  t(
                                    `sensitiveContent.presetNames.${rule.rule_id}`,
                                  )
                                }}
                              </p>
                            </div>
                            <div class="p-3.5">
                              <HashConfigEditor
                                v-model="rule.hash"
                                :limits="view.limits"
                                :default-prefix="
                                  view.catalog.find(
                                    (p) => p.rule_id === rule.rule_id,
                                  )!.default_prefix
                                "
                                :default-suffix="view.limits.default_suffix"
                                :id-prefix="rule.rule_id"
                              />
                            </div>
                          </PopoverContent>
                        </Popover>
                      </span>
                    </TooltipTrigger>
                    <TooltipContent side="top">
                      {{ t("sensitiveContent.hashSettings") }}
                    </TooltipContent>
                  </Tooltip>
                </div>
              </li>
            </ul>
          </section>

          <!-- Excluded Channels Card -->
          <section
            class="min-w-0 overflow-hidden rounded-xl border border-gray-200 bg-white"
            data-sensitive-provider-list
          >
            <div
              class="flex items-center justify-between gap-2 border-b border-gray-100 bg-gray-50/60 px-4 py-3"
            >
              <div class="flex items-center gap-1.5">
                <ShieldOff class="size-4 text-gray-500" aria-hidden="true" />
                <h2 class="text-sm font-semibold text-gray-900">
                  {{ t("sensitiveContent.providers") }}
                </h2>
                <HelpHint
                  :label="t('sensitiveContent.providers')"
                  :content="t('sensitiveContent.providerHelp')"
                  class="size-5"
                />
              </div>
              <span
                class="rounded-full border border-gray-200/80 bg-white px-2 py-0.5 text-[11px] font-medium tabular-nums text-gray-600"
              >{{ draft.excluded_provider_ids.length }} /
                {{ providerOptions.length }}</span>
            </div>

            <div class="p-3.5">
              <div v-if="providerOptions.length > 8" class="relative mb-3">
                <Search
                  class="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-gray-400"
                  aria-hidden="true"
                />
                <Input
                  v-model="providerSearch"
                  :placeholder="t('sensitiveContent.searchProviders')"
                  :aria-label="t('sensitiveContent.searchProviders')"
                  class="h-8 bg-white pr-8 pl-8 text-xs"
                />
                <Button
                  v-if="providerSearch"
                  variant="ghost"
                  size="icon"
                  class="absolute top-0 right-0 size-8 min-h-0 sm:size-8 sm:min-h-0 text-gray-400 hover:text-gray-700"
                  :aria-label="t('common.clear')"
                  @click="providerSearch = ''"
                >
                  <X class="size-3.5" aria-hidden="true" />
                </Button>
              </div>

              <div
                v-if="!providerOptions.length"
                class="rounded-lg bg-gray-50/70 py-8 text-center text-xs text-gray-500"
              >
                {{ t("sensitiveContent.noProviders") }}
              </div>
              <div
                v-else-if="!filteredProviders.length"
                class="rounded-lg bg-gray-50/70 py-8 text-center text-xs text-gray-500"
              >
                {{ t("common.noData") }}
              </div>
              <div
                v-else
                class="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-1"
              >
                <div
                  v-for="provider in filteredProviders"
                  :key="provider.id"
                  class="flex min-w-0 items-center gap-2.5 rounded-lg border px-3 py-2.5 transition-colors"
                  :class="
                    provider.unavailable
                      ? 'border-amber-200/90 bg-amber-50/60'
                      : draft.excluded_provider_ids.includes(provider.id)
                        ? 'border-gray-300 bg-gray-50/90'
                        : 'border-gray-100 bg-white hover:border-gray-200 hover:bg-gray-50/40'
                  "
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
                    class="min-w-0 flex-1 cursor-pointer break-words text-[13px] font-medium leading-snug"
                    :class="
                      provider.unavailable
                        ? 'text-amber-800'
                        : draft.excluded_provider_ids.includes(provider.id)
                          ? 'text-gray-900'
                          : 'text-gray-700'
                    "
                  >{{ provider.name }}</Label>
                </div>
              </div>
            </div>
          </section>
        </div>

        <!-- Exact Text Rules Card -->
        <section
          class="min-w-0 overflow-hidden rounded-xl border border-gray-200 bg-white"
          data-sensitive-exact-list
        >
          <div
            class="flex flex-wrap items-center justify-between gap-2 border-b border-gray-100 bg-gray-50/60 px-4 py-3"
          >
            <div class="flex items-center gap-2">
              <TextSearch class="size-4 text-gray-500" aria-hidden="true" />
              <h2 class="text-sm font-semibold text-gray-900">
                {{ t("sensitiveContent.exactRules") }}
              </h2>
              <span
                class="rounded-full border border-gray-200/80 bg-white px-2 py-0.5 text-[11px] font-medium tabular-nums text-gray-600"
              >{{ draft.exact_rules.length }} /
                {{ view.limits.exact_rules }}</span>
              <HelpHint
                v-if="!dirty && view.warnings.length"
                :label="t('sensitiveContent.ruleWarnings')"
                class="size-5"
              >
                <ul class="flex flex-col gap-1">
                  <li v-for="(warning, at) in view.warnings" :key="at">
                    {{ t(`sensitiveContent.warnings.${warning.code}`) }}
                  </li>
                </ul>
              </HelpHint>
            </div>
            <Button
              variant="outline"
              size="sm"
              class="h-8 min-h-0 sm:h-8 sm:min-h-0 gap-1.5 rounded-lg border-gray-200 bg-white px-3 text-xs font-medium text-gray-800 shadow-none hover:bg-gray-50"
              data-add-exact
              :disabled="draft.exact_rules.length >= view.limits.exact_rules"
              @click="editExact(null)"
            >
              <Plus class="size-3.5" aria-hidden="true" />
              <span>{{ t("sensitiveContent.addExact") }}</span>
            </Button>
          </div>

          <div
            v-if="!draft.exact_rules.length"
            class="flex flex-col items-center justify-center px-4 py-12 text-center"
          >
            <TextSearch
              class="size-8 stroke-1 text-gray-300"
              aria-hidden="true"
            />
            <p class="mt-2 text-xs font-medium text-gray-500">
              {{ t("sensitiveContent.empty") }}
            </p>
            <Button
              v-if="draft.exact_rules.length < view.limits.exact_rules"
              variant="outline"
              size="sm"
              class="mt-3.5 h-8 min-h-0 sm:h-8 sm:min-h-0 gap-1.5 rounded-lg border-gray-200 bg-white px-3 text-xs font-medium text-gray-800 shadow-none hover:bg-gray-50"
              @click="editExact(null)"
            >
              <Plus class="size-3.5" aria-hidden="true" />
              <span>{{ t("sensitiveContent.addExact") }}</span>
            </Button>
          </div>

          <template v-else>
            <Table
              class="hidden text-sm md:table"
              container-class="hidden md:block"
            >
              <TableHeader>
                <TableRow class="bg-gray-50/40 hover:bg-gray-50/40">
                  <TableHead class="text-xs font-medium text-gray-500">{{
                    t("sensitiveContent.original")
                  }}</TableHead>
                  <TableHead class="text-xs font-medium text-gray-500">{{
                    t("sensitiveContent.target")
                  }}</TableHead>
                  <TableHead class="text-xs font-medium text-gray-500">{{
                    t("sensitiveContent.action")
                  }}</TableHead>
                  <TableHead class="text-xs font-medium text-gray-500">{{
                    t("sensitiveContent.enabled")
                  }}</TableHead>
                  <TableHead class="text-right text-xs font-medium text-gray-500">{{
                    t("common.actions")
                  }}</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                <TableRow
                  v-for="(rule, at) in draft.exact_rules"
                  :key="rule.id ?? at"
                  class="transition-colors hover:bg-gray-50/60"
                  data-sensitive-exact-row
                >
                  <TableCell
                    class="max-w-72 align-middle"
                    :class="!rule.enabled && 'opacity-55'"
                  >
                    <code
                      class="inline-block max-w-full rounded-md bg-gray-100/90 px-2 py-0.5 font-mono text-xs whitespace-pre-wrap break-all text-gray-800"
                    >{{ rule.original }}</code>
                  </TableCell>
                  <TableCell
                    class="max-w-72 align-middle"
                    :class="!rule.enabled && 'opacity-55'"
                  >
                    <span
                      v-if="rule.action === 'BLOCK'"
                      class="text-xs text-gray-300"
                    >/</span>
                    <code
                      v-else-if="savedTarget(rule)"
                      class="inline-block max-w-full rounded-md border border-gray-200/80 bg-gray-50 px-2 py-0.5 font-mono text-xs whitespace-pre-wrap break-all text-gray-700"
                    >{{ savedTarget(rule) }}</code>
                    <span v-else class="text-xs italic text-gray-400">{{
                      t("sensitiveContent.targetAfterSave")
                    }}</span>
                  </TableCell>
                  <TableCell class="align-middle whitespace-nowrap">
                    <span
                      class="inline-flex items-center gap-1.5 rounded-full px-2 py-0.5 text-[11px] font-medium"
                      :class="
                        rule.action === 'BLOCK'
                          ? 'bg-red-50 text-red-700'
                          : 'bg-gray-100 text-gray-700'
                      "
                    >
                      <span
                        class="size-1.5 rounded-full"
                        :class="
                          rule.action === 'BLOCK' ? 'bg-red-500' : 'bg-gray-500'
                        "
                        aria-hidden="true"
                      />
                      <span>{{ t(`sensitiveContent.actions.${rule.action}`) }}</span>
                    </span>
                  </TableCell>
                  <TableCell class="align-middle">
                    <Switch
                      :model-value="rule.enabled"
                      :aria-label="t('sensitiveContent.enabled')"
                      @update:model-value="rule.enabled = $event"
                    />
                  </TableCell>
                  <TableCell class="align-middle">
                    <div class="flex justify-end gap-1">
                      <Button
                        variant="ghost"
                        size="sm"
                        class="h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 rounded-md px-2 text-xs font-medium text-gray-700 hover:bg-gray-100 hover:text-gray-900"
                        @click="editExact(at)"
                      >
                        <Pencil class="size-3.5 text-gray-400" aria-hidden="true" />
                        <span>{{ t("common.edit") }}</span>
                      </Button>
                      <Button
                        variant="ghost"
                        size="sm"
                        class="h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 rounded-md px-2 text-xs font-medium text-red-600 hover:bg-red-50 hover:text-red-700"
                        @click="draft.exact_rules.splice(at, 1)"
                      >
                        <Trash2 class="size-3.5" aria-hidden="true" />
                        <span>{{ t("common.delete") }}</span>
                      </Button>
                    </div>
                  </TableCell>
                </TableRow>
              </TableBody>
            </Table>

            <ul class="divide-y divide-gray-100 md:hidden">
              <li
                v-for="(rule, at) in draft.exact_rules"
                :key="rule.id ?? at"
                class="flex flex-col gap-2.5 px-4 py-3.5"
                data-sensitive-exact-mobile
              >
                <div class="flex items-start justify-between gap-3">
                  <code
                    class="min-w-0 rounded-md bg-gray-100/90 px-2 py-0.5 font-mono text-xs whitespace-pre-wrap break-all text-gray-800"
                    :class="!rule.enabled && 'opacity-55'"
                  >{{ rule.original }}</code>
                  <Switch
                    :model-value="rule.enabled"
                    class="shrink-0"
                    :aria-label="t('sensitiveContent.enabled')"
                    @update:model-value="rule.enabled = $event"
                  />
                </div>
                <div
                  v-if="rule.action === 'REPLACE'"
                  class="flex items-start gap-1.5"
                  :class="!rule.enabled && 'opacity-55'"
                >
                  <ArrowRight
                    class="mt-1 size-3 shrink-0 text-gray-400"
                    aria-hidden="true"
                  />
                  <code
                    v-if="savedTarget(rule)"
                    class="min-w-0 rounded-md border border-gray-200/80 bg-gray-50 px-2 py-0.5 font-mono text-xs whitespace-pre-wrap break-all text-gray-700"
                  >{{ savedTarget(rule) }}</code>
                  <span v-else class="text-xs italic text-gray-400">{{
                    t("sensitiveContent.targetAfterSave")
                  }}</span>
                </div>
                <div class="flex items-center justify-between gap-3 pt-0.5">
                  <span
                    class="inline-flex items-center gap-1.5 rounded-full px-2 py-0.5 text-[11px] font-medium"
                    :class="
                      rule.action === 'BLOCK'
                        ? 'bg-red-50 text-red-700'
                        : 'bg-gray-100 text-gray-700'
                    "
                  >
                    <span
                      class="size-1.5 rounded-full"
                      :class="
                        rule.action === 'BLOCK' ? 'bg-red-500' : 'bg-gray-500'
                      "
                      aria-hidden="true"
                    />
                    <span>{{ t(`sensitiveContent.actions.${rule.action}`) }}</span>
                  </span>
                  <div class="flex gap-1">
                    <Button
                      variant="ghost"
                      size="sm"
                      class="h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 rounded-md px-2 text-xs font-medium text-gray-700 hover:bg-gray-100 hover:text-gray-900"
                      @click="editExact(at)"
                    >
                      <Pencil class="size-3.5 text-gray-400" aria-hidden="true" />
                      <span>{{ t("common.edit") }}</span>
                    </Button>
                    <Button
                      variant="ghost"
                      size="sm"
                      class="h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 rounded-md px-2 text-xs font-medium text-red-600 hover:bg-red-50 hover:text-red-700"
                      @click="draft.exact_rules.splice(at, 1)"
                    >
                      <Trash2 class="size-3.5" aria-hidden="true" />
                      <span>{{ t("common.delete") }}</span>
                    </Button>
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
          class="flex h-[min(44rem,calc(100dvh-2rem))] min-w-0 flex-col gap-0 overflow-hidden p-0 shadow-lg sm:max-w-3xl sm:gap-0 sm:p-0 [padding-bottom:0] sm:[padding-bottom:0]"
          data-sensitive-preview
        >
          <DialogHeader class="shrink-0 border-b border-gray-100 px-5 py-4 text-left">
            <DialogTitle class="flex items-center gap-1.5 text-base font-semibold text-gray-900">
              <span>{{ t("sensitiveContent.preview") }}</span>
              <HelpHint :label="t('sensitiveContent.preview')">
                <div class="flex flex-col gap-2">
                  <p>{{ t("sensitiveContent.previewHelp") }}</p>
                  <p>{{ t("sensitiveContent.customAmbiguity") }}</p>
                </div>
              </HelpHint>
            </DialogTitle>
          </DialogHeader>

          <form
            v-if="previewOpen && view"
            class="flex min-h-0 flex-1 flex-col"
            @submit.prevent="runPreview"
          >
            <div class="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-5 py-4">
              <div class="flex flex-col gap-1.5">
                <div class="flex flex-wrap items-center justify-between gap-2">
                  <Label
                    for="sensitive-preview-text"
                    class="text-xs font-medium text-gray-700"
                  >{{ t("sensitiveContent.previewText") }}</Label>
                  <span
                    class="rounded bg-gray-100 px-1.5 py-0.5 font-mono text-[11px] tabular-nums text-gray-500"
                  >{{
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
                  class="min-h-24 resize-y bg-white font-mono text-xs leading-relaxed"
                />
              </div>

              <div class="flex flex-col gap-1.5">
                <Label
                  for="sensitive-preview-provider"
                  class="text-xs font-medium text-gray-700"
                >{{ t("sensitiveContent.previewProvider") }}</Label>
                <Select v-model="previewProvider">
                  <SelectTrigger
                    id="sensitive-preview-provider"
                    class="h-9 min-h-0 sm:h-9 sm:min-h-0 w-full rounded-lg border-gray-200 bg-white text-xs shadow-none"
                  >
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectGroup>
                      <SelectItem value="all">{{
                        t("sensitiveContent.includedProvider")
                      }}</SelectItem>
                      <SelectItem
                        v-for="provider in providerOptions"
                        :key="provider.id"
                        :value="String(provider.id)"
                      >{{ provider.name }}</SelectItem>
                    </SelectGroup>
                  </SelectContent>
                </Select>
              </div>

              <div
                v-if="previewTooLarge || previewError"
                role="alert"
                class="flex items-start gap-2 rounded-lg border border-red-200/80 bg-red-50/80 px-3 py-2.5 text-xs text-red-700"
              >
                <AlertCircle
                  class="mt-0.5 size-3.5 shrink-0 text-red-600"
                  aria-hidden="true"
                />
                <span>{{
                  t(
                    previewTooLarge
                      ? "sensitiveContent.previewTooLarge"
                      : "sensitiveContent.previewFailed",
                  )
                }}</span>
              </div>

              <div
                v-if="preview"
                class="flex flex-col gap-3 rounded-xl border border-gray-200 bg-gray-50/50 p-4"
                data-preview-result
              >
                <div class="flex flex-wrap items-center justify-between gap-2">
                  <span
                    class="inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-xs font-medium"
                    :class="previewOutcomeBadgeClass(preview.outcome)"
                  >
                    <span
                      class="size-1.5 rounded-full"
                      :class="previewOutcomeDotClass(preview.outcome)"
                      aria-hidden="true"
                    />
                    <span>{{ t(`sensitiveContent.outcomes.${preview.outcome}`) }}</span>
                  </span>
                  <span class="text-xs tabular-nums text-gray-500">{{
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
                    <Label
                      for="sensitive-preview-result"
                      class="text-xs font-medium text-gray-700"
                    >{{ t("sensitiveContent.sentText") }}</Label>
                    <Textarea
                      id="sensitive-preview-result"
                      :model-value="preview.result_text"
                      readonly
                      autocomplete="off"
                      spellcheck="false"
                      class="min-h-28 resize-none border-gray-200 bg-white font-mono text-xs leading-relaxed text-gray-800"
                    />
                  </div>
                  <div class="flex min-w-0 flex-col gap-1.5">
                    <Label
                      for="sensitive-preview-restored"
                      class="text-xs font-medium text-gray-700"
                    >{{ t("sensitiveContent.restoredText") }}</Label>
                    <Textarea
                      id="sensitive-preview-restored"
                      :model-value="preview.restored_text ?? ''"
                      readonly
                      autocomplete="off"
                      spellcheck="false"
                      class="min-h-28 resize-none border-gray-200 bg-white font-mono text-xs leading-relaxed text-gray-800"
                    />
                  </div>
                </div>

                <div
                  v-if="preview.rules.length || preview.warnings.length"
                  class="flex flex-col gap-1.5 border-t border-gray-200/70 pt-3"
                >
                  <span class="text-[11px] font-medium text-gray-500">{{
                    t("sensitiveContent.ruleWarnings")
                  }}</span>
                  <ul class="flex flex-col gap-1 text-xs text-gray-700">
                    <li
                      v-for="(rule, at) in preview.rules"
                      :key="at"
                      class="flex flex-wrap items-center gap-1.5 rounded-md border border-gray-200/70 bg-white px-2.5 py-1.5"
                    >
                      <span class="font-medium text-gray-900">{{
                        rule.rule_id.kind === "PRESET"
                          ? t(`sensitiveContent.presetNames.${rule.rule_id.id}`)
                          : t("sensitiveContent.exactNumber", {
                              number: at + 1,
                            })
                      }}</span>
                      <span class="text-gray-300">·</span>
                      <span
                        class="rounded-full px-1.5 py-0.5 text-[10px] font-medium"
                        :class="
                          rule.action === 'BLOCK'
                            ? 'bg-red-50 text-red-700'
                            : 'bg-gray-100 text-gray-700'
                        "
                      >{{ t(`sensitiveContent.actions.${rule.action}`) }}</span>
                      <span class="text-gray-300">·</span>
                      <span class="tabular-nums text-gray-500">{{
                        t("sensitiveContent.ruleCounts", {
                          candidates: rule.candidates,
                          replacements: rule.replacements,
                        })
                      }}</span>
                    </li>
                    <li
                      v-for="(warning, at) in preview.warnings"
                      :key="`warning-${at}`"
                      class="flex items-start gap-1.5 rounded-md border border-amber-200/80 bg-amber-50/70 px-2.5 py-1.5 text-amber-800"
                    >
                      <AlertTriangle
                        class="mt-0.5 size-3.5 shrink-0 text-amber-600"
                        aria-hidden="true"
                      />
                      <span>{{
                        t(`sensitiveContent.warnings.${warning.code}`)
                      }}</span>
                    </li>
                  </ul>
                </div>
              </div>
            </div>

            <DialogFooter
              class="shrink-0 flex-row justify-end gap-2 border-t border-gray-100 bg-gray-50/60 px-5 py-3.5"
            >
              <Button
                type="button"
                variant="ghost"
                size="sm"
                class="h-9 min-h-0 sm:h-9 sm:min-h-0 px-3 text-xs text-gray-600 hover:bg-gray-100 hover:text-gray-900"
                @click="closePreview"
              >{{ t("common.close") }}</Button>
              <Button
                type="submit"
                size="sm"
                class="h-9 min-h-0 sm:h-9 sm:min-h-0 gap-1.5 rounded-lg bg-gray-900 px-4 text-xs font-medium text-white shadow-none hover:bg-gray-800"
                data-run-preview
                :disabled="
                  previewBusy || Boolean(previewTooLarge) || Boolean(draftError)
                "
              >
                <Play class="size-3.5" aria-hidden="true" />
                <span>{{ t("sensitiveContent.runPreview") }}</span>
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </template>
  </CrudPageLayout>
</template>
