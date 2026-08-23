<script setup lang="ts">
import { computed, reactive, ref, watch, onBeforeUnmount, onMounted } from "vue";
import { onBeforeRouteLeave, useRoute, useRouter } from "vue-router";
import { useI18n } from "vue-i18n";
import {
  Archive,
  ArrowLeft,
  ClipboardCopy,
  Copy,
  Loader2,
  Link2,
  RefreshCcw,
  RotateCcw,
  Save,
  Trash2,
} from "lucide-vue-next";

import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  archiveRateCard,
  cancelRateCardVersion,
  copyRateCard,
  createRateCardDraft,
  deleteRateCard,
  discardRateCardDraft,
  publishRateCardDraft,
  restoreRateCard,
  updateRateCard,
} from "@/services/rateCards";
import {
  getModelDetail,
  publishModelRateCardDraftAndBind,
} from "@/services/models";
import type {
  BindingExpectation,
  ModelDetailResponse,
  PreviewRateCardRequest,
  RateCardDetail,
  RateCardVersionDetail,
  RequestOutcome,
  UsageSample,
} from "@/services/types";
import { confirm, toastController } from "@/services/uiFeedback";
import { useRateCardStore } from "@/store/rateCardStore";
import { copyText } from "@/utils/clipboard";
import RateCardDraftEditor from "./components/RateCardDraftEditor.vue";
import RateCardPreviewPanel from "./components/RateCardPreviewPanel.vue";
import RateCardStatusBadges from "./components/RateCardStatusBadges.vue";
import RateCardTimeline from "./components/RateCardTimeline.vue";
import {
  buildRateCardDraftConfig,
  hydrateRateCardDraft,
  type DraftEditorIssue,
  type EditableRateCardDraft,
} from "./composables/rateCardDraftEditor";
import { normalizeRateCardError } from "./composables/rateCardErrors";
import { buildRateCardLifecycleCapabilities } from "./composables/rateCardEditState";

const route = useRoute();
const router = useRouter();
const { t } = useI18n();
const store = useRateCardStore();
const id = computed(() => Number(route.params.id));
const editor = ref<EditableRateCardDraft | null>(null);
const editorIssues = ref<DraftEditorIssue[]>([]);
const metadata = reactive({ name: "", description: "" });
const metadataDirty = ref(false);
const copyForm = reactive({
  visible: false,
  sourceVersionId: 0,
  name: "",
  description: "",
  loading: false,
  error: null as string | null,
});
const leaveWithoutConfirmation = ref(false);
const bindContext = ref<ModelDetailResponse | null>(null);
const bindContextLoading = ref(false);
const bindContextError = ref<string | null>(null);

const detail = computed(() => store.detail);
const draftVersion = computed(() =>
  detail.value?.versions.find((version) => version.state === "DRAFT") ?? null,
);
const capabilities = computed(() =>
  detail.value ? buildRateCardLifecycleCapabilities(detail.value) : null,
);
const mutationBusy = computed(
  () => store.mutationLoading || store.saveLoading || copyForm.loading,
);
const hasUnsavedChanges = computed(
  () => store.draftDirty || metadataDirty.value,
);
const bindModelId = computed(() => {
  const value = typeof route.query.bindModelId === "string"
    ? Number(route.query.bindModelId)
    : Number.NaN;
  return Number.isSafeInteger(value) && value > 0 ? value : null;
});

function hydrateMetadata(next: RateCardDetail): void {
  metadata.name = next.name;
  metadata.description = next.description ?? "";
  metadataDirty.value = false;
}

function hydrateDraft(next: RateCardDetail): void {
  const draft = next.versions.find((version) => version.state === "DRAFT");
  editor.value = draft ? hydrateRateCardDraft(draft) : null;
  editorIssues.value = [];
}

async function load(): Promise<void> {
  if (!Number.isSafeInteger(id.value) || id.value <= 0) return;
  try {
    const next = await store.loadDetail(id.value);
    if (next) {
      hydrateMetadata(next);
      hydrateDraft(next);
    }
  } catch {
    // The Store owns the visible load error.
  }
}

async function loadBindContext(): Promise<void> {
  const modelId = bindModelId.value;
  bindContext.value = null;
  bindContextError.value = null;
  if (modelId === null) return;
  bindContextLoading.value = true;
  try {
    bindContext.value = await getModelDetail(modelId);
  } catch (error) {
    bindContextError.value = normalizeRateCardError(
      error,
      t("modelRateCard.publishBind.loading"),
    ).message;
  } finally {
    bindContextLoading.value = false;
  }
}

async function loadPage(): Promise<void> {
  await Promise.all([load(), loadBindContext()]);
}

function safeReturnTarget(): string | { name: string } {
  const returnTo = typeof route.query.returnTo === "string" ? route.query.returnTo : null;
  return returnTo?.startsWith("/") && !returnTo.startsWith("//")
    ? returnTo
    : { name: "RateCard" };
}

function back(): void {
  void router.push(safeReturnTarget());
}

function onMetadataInput(): void {
  metadataDirty.value = true;
}

function markDraftDirty(): void {
  store.markDraftDirty();
  editorIssues.value = [];
}

async function runMutation(
  operation: (current: RateCardDetail) => Promise<RateCardDetail>,
  options: { rehydrateDraft?: boolean } = {},
): Promise<RateCardDetail | null> {
  const current = detail.value;
  if (!current) return null;
  try {
    const next = await store.runDetailMutation(
      () => operation(current),
      { preserveDraftDirty: !options.rehydrateDraft },
    );
    if (next && options.rehydrateDraft) hydrateDraft(next);
    return next;
  } catch {
    return null;
  }
}

async function saveMetadata(): Promise<void> {
  const current = detail.value;
  if (!current || !metadataDirty.value) return;
  const name = metadata.name.trim();
  if (!name) {
    toastController.error(t("rateCardEditPage.metadata.nameRequired"));
    return;
  }
  const next = await runMutation(() =>
    updateRateCard(current.id, {
      expected_card_revision: current.revision,
      name,
      description: metadata.description.trim() || null,
    }),
  );
  if (next) {
    hydrateMetadata(next);
    toastController.success(t("rateCardEditPage.messages.metadataSaved"));
  }
}

async function saveDraft(requirePublishable = false): Promise<RateCardDetail | null> {
  const currentEditor = editor.value;
  if (!currentEditor || !detail.value) return null;
  const built = buildRateCardDraftConfig(
    currentEditor,
    detail.value.model_kind,
    requirePublishable,
  );
  if (!built.ok) {
    editorIssues.value = built.issues;
    return null;
  }
  editorIssues.value = [];
  try {
    const next = await store.saveDraft(detail.value.id, {
      expected_draft_revision: currentEditor.revision,
      ...built.config,
    });
    if (next) hydrateDraft(next);
    if (next && !requirePublishable) {
      toastController.success(t("rateCardEditPage.messages.draftSaved"));
    }
    return next;
  } catch {
    return null;
  }
}

async function publishDraft(): Promise<void> {
  if (!editor.value || !detail.value) return;
  const validated = buildRateCardDraftConfig(editor.value, detail.value.model_kind, true);
  if (!validated.ok) {
    editorIssues.value = validated.issues;
    return;
  }
  let current = detail.value;
  if (store.draftDirty) {
    const saved = await saveDraft(true);
    if (!saved) return;
    current = saved;
  }
  const draft = current.versions.find((version) => version.state === "DRAFT");
  if (!draft) return;
  const immediate = draft.config.effective_from === null;
  const accepted = await confirm({
    title: immediate
      ? t("rateCardEditPage.confirm.publishImmediateTitle")
      : t("rateCardEditPage.confirm.publishFutureTitle"),
    description: immediate
      ? t("rateCardEditPage.confirm.publishImmediateDescription")
      : t("rateCardEditPage.confirm.publishFutureDescription", {
          timestamp: new Date(draft.config.effective_from ?? 0).toISOString(),
        }),
    confirmText: t("rateCardEditPage.draft.publish"),
  });
  if (!accepted) return;
  const next = await runMutation(
    () => publishRateCardDraft(current.id, {
      expected_card_revision: current.revision,
      expected_draft_revision: draft.revision,
    }),
    { rehydrateDraft: true },
  );
  if (next) toastController.success(t("rateCardEditPage.messages.published"));
}

async function discardDraft(): Promise<void> {
  const current = detail.value;
  const draft = draftVersion.value;
  if (!current || !draft) return;
  if (!(await confirm({
    title: t("rateCardEditPage.confirm.discardTitle"),
    description: t("rateCardEditPage.confirm.discardDescription"),
    confirmText: t("rateCardEditPage.draft.discard"),
  }))) return;
  const next = await runMutation(
    () => discardRateCardDraft(current.id, {
      expected_card_revision: current.revision,
      expected_draft_revision: draft.revision,
    }),
    { rehydrateDraft: true },
  );
  if (next) toastController.success(t("rateCardEditPage.messages.discarded"));
}

async function createDraft(sourceVersionId: number): Promise<void> {
  const current = detail.value;
  if (!current) return;
  const next = await runMutation(
    () => createRateCardDraft(current.id, {
      expected_card_revision: current.revision,
      source_version_id: sourceVersionId,
    }),
    { rehydrateDraft: true },
  );
  if (next) toastController.success(t("rateCardEditPage.messages.draftCreated"));
}

async function cancelVersion(versionId: number): Promise<void> {
  const current = detail.value;
  if (!current) return;
  if (!(await confirm({
    title: t("rateCardEditPage.confirm.cancelTitle"),
    description: t("rateCardEditPage.confirm.cancelDescription"),
    confirmText: t("rateCardEditPage.timeline.cancelFuture"),
  }))) return;
  const next = await runMutation(() =>
    cancelRateCardVersion(current.id, versionId, {
      expected_card_revision: current.revision,
    }),
  );
  if (next) toastController.success(t("rateCardEditPage.messages.cancelled"));
}

async function archive(): Promise<void> {
  const current = detail.value;
  if (!current) return;
  if (!(await confirm({
    title: t("rateCardEditPage.confirm.archiveTitle"),
    description: t("rateCardEditPage.confirm.archiveDescription"),
    confirmText: t("rateCardEditPage.actions.archive"),
  }))) return;
  await runMutation(() =>
    archiveRateCard(current.id, { expected_card_revision: current.revision }),
  );
}

async function restore(): Promise<void> {
  const current = detail.value;
  if (!current) return;
  await runMutation(() =>
    restoreRateCard(current.id, { expected_card_revision: current.revision }),
  );
}

async function removeCard(): Promise<void> {
  const current = detail.value;
  if (!current) return;
  if (!(await confirm({
    title: t("rateCardEditPage.confirm.deleteTitle", { name: current.name }),
    description: t("rateCardEditPage.confirm.deleteDescription"),
    confirmText: t("rateCardEditPage.actions.delete"),
  }))) return;
  try {
    await deleteRateCard(current.id, { expected_card_revision: current.revision });
    leaveWithoutConfirmation.value = true;
    await router.push({ name: "RateCard" });
  } catch (error) {
    toastController.error(normalizeRateCardError(error).message);
  }
}

function openCopy(versionId: number): void {
  const current = detail.value;
  if (!current) return;
  copyForm.visible = true;
  copyForm.sourceVersionId = versionId;
  copyForm.name = `${current.name} copy`;
  copyForm.description = current.description ?? "";
  copyForm.error = null;
}

function copySourceVersion(): RateCardVersionDetail | null {
  return detail.value?.versions.find((version) => version.id === copyForm.sourceVersionId) ?? null;
}

async function submitCopy(): Promise<void> {
  const source = copySourceVersion();
  if (!source || copyForm.loading) return;
  if (!copyForm.name.trim()) {
    copyForm.error = t("rateCardEditPage.metadata.nameRequired");
    return;
  }
  copyForm.loading = true;
  copyForm.error = null;
  try {
    const copied = await copyRateCard({
      source_version_id: source.id,
      expected_source_draft_revision: source.state === "DRAFT" ? source.revision : null,
      name: copyForm.name.trim(),
      description: copyForm.description.trim() || null,
    });
    leaveWithoutConfirmation.value = true;
    await router.push({
      name: "RateCardEdit",
      params: { id: copied.id },
      query: {
        ...(typeof route.query.returnTo === "string" ? { returnTo: route.query.returnTo } : {}),
        ...(typeof route.query.bindModelId === "string" ? { bindModelId: route.query.bindModelId } : {}),
      },
    });
  } catch (error) {
    copyForm.error = normalizeRateCardError(error).message;
  } finally {
    copyForm.loading = false;
  }
}

async function preview(input: {
  source: "DRAFT" | number;
  usage: UsageSample;
  requestOutcome: RequestOutcome;
}): Promise<void> {
  const current = detail.value;
  if (!current) return;
  let request: PreviewRateCardRequest;
  if (input.source === "DRAFT") {
    if (!editor.value) return;
    const built = buildRateCardDraftConfig(editor.value, current.model_kind, true);
    if (!built.ok) {
      editorIssues.value = built.issues;
      return;
    }
    request = {
      source: "INLINE_DRAFT",
      rate_card_id: current.id,
      version_id: editor.value.versionId,
      version_number: editor.value.versionNumber,
      version_revision: editor.value.revision,
      model_kind: current.model_kind,
      currency_code: current.currency_code,
      ...built.config,
      usage: input.usage,
      request_outcome: input.requestOutcome,
    };
  } else {
    const version = current.versions.find((item) => item.id === input.source);
    if (!version) return;
    request = {
      source: "PERSISTED_VERSION",
      version_id: version.id,
      ...(version.state === "DRAFT"
        ? { expected_draft_revision: version.revision }
        : {}),
      usage: input.usage,
      request_outcome: input.requestOutcome,
    };
  }
  try {
    await store.runPreview(request);
  } catch {
    // The Store owns the visible preview error.
  }
}

async function reloadAfterConflict(): Promise<void> {
  store.clearConflict();
  await load();
}

async function copyLocalDraft(): Promise<void> {
  if (!editor.value) return;
  const copied = await copyText(JSON.stringify(editor.value, null, 2));
  if (copied) toastController.success(t("rateCardEditPage.messages.localDraftCopied"));
}

function bindingExpectationFromContext(): BindingExpectation | null {
  if (!bindContext.value) return null;
  return bindContext.value.rate_card
    ? {
        kind: "BOUND",
        revision: bindContext.value.rate_card.binding_revision,
      }
    : { kind: "UNBOUND" };
}

async function publishAndBindModel(): Promise<void> {
  if (!editor.value || !detail.value || bindModelId.value === null) return;
  bindContextError.value = null;
  if (editor.value.effectiveFromUtc.trim()) {
    bindContextError.value = t("modelRateCard.publishBind.futureBlocked");
    return;
  }
  const built = buildRateCardDraftConfig(editor.value, detail.value.model_kind, true);
  if (!built.ok) {
    editorIssues.value = built.issues;
    return;
  }
  let current = detail.value;
  if (store.draftDirty) {
    const saved = await saveDraft(true);
    if (!saved) return;
    current = saved;
  }
  const draft = current.versions.find((version) => version.state === "DRAFT");
  const expectedBinding = bindingExpectationFromContext();
  if (!draft || !expectedBinding) return;
  if (!(await confirm({
    title: t("modelRateCard.publishBind.title"),
    description: t("modelRateCard.publishBind.description", { modelId: bindModelId.value }),
    confirmText: t("modelRateCard.publishBind.submit"),
  }))) return;
  bindContextLoading.value = true;
  try {
    await publishModelRateCardDraftAndBind(bindModelId.value, {
      rate_card_id: current.id,
      expected_card_revision: current.revision,
      expected_draft_revision: draft.revision,
      expected_binding: expectedBinding,
    });
    toastController.success(t("modelRateCard.messages.publishedAndBound"));
    leaveWithoutConfirmation.value = true;
    await router.push(safeReturnTarget());
  } catch (error) {
    bindContextError.value = normalizeRateCardError(error).message;
  } finally {
    bindContextLoading.value = false;
  }
}

watch(
  () => [id.value, bindModelId.value] as const,
  (next, previous) => {
    if (next[0] === previous?.[0] && next[1] === previous?.[1]) return;
    leaveWithoutConfirmation.value = false;
    void loadPage();
  },
);
onMounted(() => void loadPage());
onBeforeUnmount(() => store.stop());
onBeforeRouteLeave(async () => {
  if (leaveWithoutConfirmation.value || !hasUnsavedChanges.value) return true;
  return confirm({
    title: t("rateCardEditPage.confirm.leaveTitle"),
    description: t("rateCardEditPage.confirm.leaveDescription"),
    confirmText: t("rateCardEditPage.confirm.leaveConfirm"),
  });
});
</script>

<template>
  <CrudPageLayout
    :title="detail?.name ?? $t('rateCardEditPage.title')"
    :loading="store.detailLoading"
    :error="store.detailError?.message"
    :empty="!detail"
    content-class="space-y-4"
  >
    <template #actions>
      <Button variant="outline" class="w-full sm:w-auto" @click="back">
        <ArrowLeft class="h-4 w-4" />
        {{ $t("rateCardEditPage.back") }}
      </Button>
      <Button variant="outline" class="w-full sm:w-auto" :disabled="store.detailLoading" @click="loadPage">
        <RefreshCcw class="h-4 w-4" />
        {{ $t("common.refresh") }}
      </Button>
    </template>
    <template #loading>
      <div class="flex items-center justify-center py-20 text-sm text-gray-500">
        <Loader2 class="mr-2 h-5 w-5 animate-spin" />
        {{ $t("rateCardEditPage.loading") }}
      </div>
    </template>
    <template #error="{ error }">
      <div class="rounded-xl border border-red-200 bg-red-50 p-4 text-sm text-red-700">{{ error }}</div>
    </template>
    <template #empty>
      <div class="rounded-xl border border-dashed border-gray-300 py-16 text-center text-sm text-gray-500">
        {{ $t("rateCardEditPage.notFound") }}
      </div>
    </template>

    <template v-if="detail">
      <section v-if="store.conflict" role="alert" class="rounded-xl border border-amber-300 bg-amber-50 p-4">
        <h2 class="font-semibold text-amber-900">{{ $t("rateCardEditPage.conflict.title") }}</h2>
        <p class="mt-1 text-sm leading-6 text-amber-800">{{ $t("rateCardEditPage.conflict.description") }}</p>
        <p class="mt-1 text-xs text-amber-700">{{ store.conflict.message }}</p>
        <div class="mt-3 flex flex-col gap-2 sm:flex-row">
          <Button variant="outline" @click="copyLocalDraft"><ClipboardCopy class="h-4 w-4" />{{ $t("rateCardEditPage.conflict.copy") }}</Button>
          <Button @click="reloadAfterConflict"><RefreshCcw class="h-4 w-4" />{{ $t("rateCardEditPage.conflict.reload") }}</Button>
        </div>
      </section>

      <section v-if="bindModelId !== null" class="rounded-xl border border-gray-900 bg-gray-900 p-4 text-white sm:p-5">
        <div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
          <div>
            <h2 class="font-semibold">{{ $t("modelRateCard.publishBind.title") }}</h2>
            <p class="mt-1 text-sm leading-6 text-gray-300">{{ $t("modelRateCard.publishBind.description", { modelId: bindModelId }) }}</p>
            <p v-if="bindContextError" role="alert" class="mt-2 text-sm text-red-300">{{ bindContextError }}</p>
          </div>
          <Button variant="secondary" class="w-full shrink-0 sm:w-auto" :disabled="bindContextLoading || mutationBusy || !editor" @click="publishAndBindModel">
            <Loader2 v-if="bindContextLoading" class="h-4 w-4 animate-spin" />
            <Link2 v-else class="h-4 w-4" />
            {{ $t("modelRateCard.publishBind.submit") }}
          </Button>
        </div>
      </section>

      <section class="space-y-5 rounded-xl border border-gray-200 bg-white p-4 sm:p-6">
        <div class="flex flex-col gap-4 lg:flex-row lg:items-start lg:justify-between">
          <div>
            <p class="text-xs font-medium uppercase tracking-wide text-gray-500">#{{ detail.id }}</p>
            <h2 class="mt-1 text-lg font-semibold text-gray-900">{{ detail.name }}</h2>
            <p class="mt-2 text-sm font-medium text-gray-700">{{ detail.model_kind }} · {{ detail.currency_code }}</p>
            <p class="mt-1 text-xs text-gray-500">{{ $t("rateCardEditPage.metadata.immutable") }}</p>
          </div>
          <div class="flex flex-col items-start gap-3 lg:items-end">
            <RateCardStatusBadges :card="detail" />
            <div class="grid w-full grid-cols-1 gap-2 sm:flex sm:w-auto sm:flex-wrap">
              <Button v-if="capabilities?.canArchive" variant="outline" :disabled="mutationBusy" @click="archive"><Archive class="h-4 w-4" />{{ $t("rateCardEditPage.actions.archive") }}</Button>
              <Button v-if="capabilities?.canRestore" variant="outline" :disabled="mutationBusy" @click="restore"><RotateCcw class="h-4 w-4" />{{ $t("rateCardEditPage.actions.restore") }}</Button>
              <Button v-if="capabilities?.canDelete" variant="destructive" :disabled="mutationBusy" @click="removeCard"><Trash2 class="h-4 w-4" />{{ $t("rateCardEditPage.actions.delete") }}</Button>
            </div>
          </div>
        </div>

        <div class="grid grid-cols-1 gap-4 border-t border-gray-100 pt-5 lg:grid-cols-2">
          <div>
            <Label for="rate-card-name">{{ $t("rateCardEditPage.metadata.name") }}</Label>
            <Input id="rate-card-name" v-model="metadata.name" class="mt-1.5" :disabled="detail.state !== 'ACTIVE'" @update:model-value="onMetadataInput" />
          </div>
          <div class="lg:row-span-2">
            <Label for="rate-card-description">{{ $t("rateCardEditPage.metadata.description") }}</Label>
            <textarea id="rate-card-description" v-model="metadata.description" class="mt-1.5 min-h-24 w-full rounded-md border border-gray-200 bg-white px-3 py-2 text-sm outline-none focus-visible:border-gray-500 focus-visible:ring-2 focus-visible:ring-gray-200 disabled:bg-gray-50 disabled:text-gray-500" :disabled="detail.state !== 'ACTIVE'" @input="onMetadataInput" />
          </div>
          <div class="flex items-end">
            <Button variant="outline" :disabled="!metadataDirty || mutationBusy || detail.state !== 'ACTIVE'" @click="saveMetadata"><Save class="h-4 w-4" />{{ $t("rateCardEditPage.metadata.save") }}</Button>
          </div>
        </div>
      </section>

      <section v-if="!editor && capabilities?.canCreateDraft" class="rounded-xl border border-gray-200 bg-white p-4 sm:p-6">
        <h2 class="text-base font-semibold text-gray-900">{{ $t("rateCardEditPage.draft.noneTitle") }}</h2>
        <p class="mt-1 text-sm text-gray-500">{{ $t("rateCardEditPage.draft.noneHint") }}</p>
        <p class="mt-4 text-xs text-gray-500">{{ $t("rateCardEditPage.draft.chooseTimelineSource") }}</p>
      </section>

      <RateCardDraftEditor
        v-if="editor"
        v-model="editor"
        :model-kind="detail.model_kind"
        :issues="editorIssues"
        :saving="mutationBusy"
        :conflict="Boolean(store.conflict)"
        @dirty="markDraftDirty"
        @save="saveDraft()"
        @publish="publishDraft"
        @discard="discardDraft"
      />

      <RateCardPreviewPanel
        :model-kind="detail.model_kind"
        :versions="detail.versions"
        :has-draft="Boolean(editor)"
        :loading="store.previewLoading"
        :error="store.previewError?.message ?? null"
        :result="store.preview"
        @preview="preview"
        @cancel="store.cancelPreview"
      />

      <RateCardTimeline
        :detail="detail"
        :busy="mutationBusy"
        @create-draft="createDraft"
        @cancel-version="cancelVersion"
        @copy-version="openCopy"
      />

      <section v-if="copyForm.visible" class="space-y-4 rounded-xl border border-gray-300 bg-gray-50 p-4 sm:p-6">
        <div class="flex items-start justify-between gap-3">
          <div>
            <h2 class="text-base font-semibold text-gray-900">{{ $t("rateCardEditPage.copy.title") }}</h2>
            <p class="mt-1 text-sm text-gray-500">{{ $t("rateCardEditPage.copy.hint", { version: copySourceVersion()?.version_number ?? '—' }) }}</p>
          </div>
          <Button variant="ghost" size="sm" :disabled="copyForm.loading" @click="copyForm.visible = false">{{ $t("common.cancel") }}</Button>
        </div>
        <div class="grid grid-cols-1 gap-3 lg:grid-cols-2">
          <div><Label for="copy-name">{{ $t("rateCardEditPage.metadata.name") }}</Label><Input id="copy-name" v-model="copyForm.name" class="mt-1.5" /></div>
          <div><Label for="copy-description">{{ $t("rateCardEditPage.metadata.description") }}</Label><Input id="copy-description" v-model="copyForm.description" class="mt-1.5" /></div>
        </div>
        <p v-if="copyForm.error" role="alert" class="text-sm text-red-700">{{ copyForm.error }}</p>
        <div class="flex justify-end">
          <Button :disabled="copyForm.loading" @click="submitCopy"><Loader2 v-if="copyForm.loading" class="h-4 w-4 animate-spin" /><Copy v-else class="h-4 w-4" />{{ $t("rateCardEditPage.copy.submit") }}</Button>
        </div>
      </section>

      <p v-if="store.mutationError && !store.conflict" role="alert" class="rounded-xl border border-red-200 bg-red-50 p-4 text-sm text-red-700">
        {{ store.mutationError.message }}
      </p>
    </template>
  </CrudPageLayout>
</template>
