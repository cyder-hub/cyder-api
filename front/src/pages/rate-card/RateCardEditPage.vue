<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { onBeforeRouteLeave, useRoute, useRouter } from "vue-router";
import { useI18n } from "vue-i18n";
import { Archive, ArrowLeft, Copy, Eye, EyeOff, Loader2, Plus, Save, Trash2 } from "lucide-vue-next";

import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  archiveRateCard,
  cancelRateCardVersion,
  createRateCardVersion,
  deleteRateCard,
  updateRateCard,
} from "@/services/rateCards";
import type { RateCardDetail, RequestOutcome, UsageSample } from "@/services/types";
import { confirm, toastController } from "@/services/uiFeedback";
import { useRateCardStore } from "@/store/rateCardStore";
import RateCardStatusBadges from "./components/RateCardStatusBadges.vue";
import RateCardPreviewPanel from "./components/RateCardPreviewPanel.vue";
import RateCardTimeline from "./components/RateCardTimeline.vue";
import RateCardVersionEditor from "./components/RateCardVersionEditor.vue";
import RateCardVersionPreview from "./components/RateCardVersionPreview.vue";
import {
  buildPricingPayload,
  createEmptyPricingEditor,
  hydratePricingEditor,
  type PricingEditorIssue,
  type PricingProfileEditorState,
} from "./composables/pricingProfileEditor";
import {
  buildRateCardEditorSnapshot,
  buildRateCardLifecycleCapabilities,
  buildRateCardMetadataSnapshot,
} from "./composables/rateCardEditState";

const route = useRoute();
const router = useRouter();
const { t } = useI18n();
const store = useRateCardStore();
const id = computed(() => Number(route.params.id));
const detail = computed(() => store.detail);
const metadata = reactive({ name: "", description: "" });
const editor = ref<PricingProfileEditorState | null>(null);
const editorIssues = ref<PricingEditorIssue[]>([]);
const leaveWithoutConfirmation = ref(false);
const metadataBaseline = ref<string | null>(null);
const editorBaseline = ref<string | null>(null);
const editorOpen = ref(false);
const previewOpen = ref(false);

const capabilities = computed(() =>
  detail.value ? buildRateCardLifecycleCapabilities(detail.value) : null,
);
const currentVersion = computed(
  () => detail.value?.versions.find((version) => version.phase === "CURRENT") ?? null,
);
const currentMetadataSnapshot = computed(() =>
  buildRateCardMetadataSnapshot(metadata),
);
const currentEditorSnapshot = computed(() =>
  editor.value ? buildRateCardEditorSnapshot(editor.value) : null,
);
const metadataDirty = computed(
  () =>
    metadataBaseline.value !== null &&
    currentMetadataSnapshot.value !== metadataBaseline.value,
);
const hasUnsavedChanges = computed(
  () =>
    metadataDirty.value ||
    (editorBaseline.value !== null &&
      currentEditorSnapshot.value !== editorBaseline.value),
);

function syncStoreDirty(): void {
  store.markUnsavedChanges(hasUnsavedChanges.value);
}

function resetEditor(next: RateCardDetail): void {
  editor.value = createEmptyPricingEditor(next.model_kind);
  editorIssues.value = [];
}

function hydrate(next: RateCardDetail): void {
  metadata.name = next.name;
  metadata.description = next.description ?? "";
  resetEditor(next);
  metadataBaseline.value = buildRateCardMetadataSnapshot(metadata);
  editorBaseline.value = editor.value
    ? buildRateCardEditorSnapshot(editor.value)
    : null;
}

async function load(): Promise<void> {
  if (!Number.isSafeInteger(id.value) || id.value <= 0) return;
  try {
    const next = await store.loadDetail(id.value);
    if (next) hydrate(next);
  } catch {
    // The store owns the visible error state.
  }
}

async function saveMetadata(): Promise<void> {
  const current = detail.value;
  if (!current || !metadata.name.trim()) return;
  try {
    const next = await store.runDetailMutation(() =>
      updateRateCard(current.id, {
        expected_revision: current.revision,
        name: metadata.name.trim(),
        description: metadata.description.trim() || null,
      }),
    );
    if (next) {
      metadata.name = next.name;
      metadata.description = next.description ?? "";
      metadataBaseline.value = buildRateCardMetadataSnapshot(metadata);
      syncStoreDirty();
      toastController.success(t("rateCardEditPage.messages.metadataSaved"));
    }
  } catch {
    // The store owns the visible mutation error.
  }
}

async function saveVersion(): Promise<void> {
  const current = detail.value;
  if (!current || !editor.value || !capabilities.value?.canCreateVersion) return;
  const built = buildPricingPayload(editor.value, current.model_kind);
  if (!built.ok) {
    editorIssues.value = built.issues;
    return;
  }
  editorIssues.value = [];
  try {
    const next = await store.runDetailMutation(() => createRateCardVersion(current.id, {
      expected_revision: current.revision,
      effective_from: built.effectiveFrom,
      pricing_schema_version: 1,
      pricing: built.pricing,
    }));
    if (next) {
      resetEditor(next);
      editorBaseline.value = editor.value
        ? buildRateCardEditorSnapshot(editor.value)
        : null;
      editorOpen.value = false;
      previewOpen.value = false;
      syncStoreDirty();
      toastController.success(t("rateCardEditPage.messages.versionCreated"));
    }
  } catch {
    // The store owns the visible mutation error.
  }
}

async function runPricingPreview(input: {
  source: "INLINE" | number;
  usage: UsageSample;
  requestOutcome: RequestOutcome;
}): Promise<void> {
  const current = detail.value;
  if (!current || !editor.value) return;
  try {
    if (input.source !== "INLINE") {
      await store.runPreview({
        source: "PERSISTED_VERSION",
        rate_card_id: current.id,
        version_id: input.source,
        usage: input.usage,
        request_outcome: input.requestOutcome,
      });
      return;
    }
    const built = buildPricingPayload(editor.value, current.model_kind, 0);
    if (!built.ok) {
      editorIssues.value = built.issues;
      store.preview = null;
      return;
    }
    editorIssues.value = [];
    await store.runPreview({
      source: "INLINE_PRICING",
      model_kind: current.model_kind,
      currency_code: current.currency_code,
      pricing_schema_version: 1,
      pricing: built.pricing,
      usage: input.usage,
      request_outcome: input.requestOutcome,
    });
  } catch {
    // The store owns the visible preview error.
  }
}

function openVersionEditor(versionId?: number): void {
  const current = detail.value;
  if (!current || !capabilities.value?.canCreateVersion) return;
  if (versionId !== undefined) {
    const version = current.versions.find((candidate) => candidate.id === versionId);
    if (!version) return;
    const next = hydratePricingEditor(version);
    next.effectiveFromUtc = new Date(Date.now() + 5 * 60_000).toISOString();
    editor.value = next;
  }
  editorOpen.value = true;
  previewOpen.value = false;
  if (versionId !== undefined) {
    window.scrollTo({ top: 0, behavior: "smooth" });
  }
}

function reuseVersion(versionId: number): void {
  openVersionEditor(versionId);
}

function togglePreview(): void {
  if (!editorOpen.value) return;
  previewOpen.value = !previewOpen.value;
}

function hideEditor(): void {
  previewOpen.value = false;
  editorOpen.value = false;
}

async function cancelVersion(versionId: number): Promise<void> {
  const current = detail.value;
  if (!current) return;
  const accepted = await confirm({
    title: t("rateCardEditPage.confirm.cancelTitle"),
    description: t("rateCardEditPage.confirm.cancelDescription"),
    confirmText: t("rateCardEditPage.timeline.cancelFuture"),
  });
  if (!accepted) return;
  try {
    await store.runDetailMutation(() =>
      cancelRateCardVersion(current.id, versionId, {
        expected_revision: current.revision,
        cancellation_reason: t("rateCardEditPage.confirm.cancelReason"),
      }),
    );
    syncStoreDirty();
  } catch {
    // The store owns the visible mutation error.
  }
}

async function archiveCard(): Promise<void> {
  const current = detail.value;
  if (!current || !capabilities.value?.canArchive) return;
  if (!(await confirm(t("rateCardEditPage.confirm.archive")))) return;
  try {
    await store.runDetailMutation(() =>
      archiveRateCard(current.id, { expected_revision: current.revision }),
    );
    syncStoreDirty();
  } catch {
    // The store owns the visible mutation error.
  }
}

async function deleteCard(): Promise<void> {
  const current = detail.value;
  if (!current || !capabilities.value?.canDelete) return;
  if (!(await confirm(t("rateCardEditPage.confirm.delete")))) return;
  try {
    await deleteRateCard(current.id, { expected_revision: current.revision });
    leaveWithoutConfirmation.value = true;
    await router.replace({ name: "RateCard" });
  } catch (error) {
    toastController.error(error instanceof Error ? error.message : String(error));
  }
}

function back(): void {
  const returnTo = typeof route.query.returnTo === "string" ? route.query.returnTo : "/rate-card";
  void router.push(returnTo);
}

watch(
  hasUnsavedChanges,
  syncStoreDirty,
  { immediate: true },
);
watch(editor, () => {
  if (!editor.value) return;
  if (store.preview || store.previewError) {
    store.cancelPreview();
    store.preview = null;
    store.previewError = null;
  }
}, { deep: true });
watch(id, () => void load());
onMounted(() => void load());
onBeforeUnmount(() => store.stop());
onBeforeRouteLeave(async () => {
  if (leaveWithoutConfirmation.value || !hasUnsavedChanges.value) return true;
  return confirm({
    title: t("rateCardEditPage.confirm.leaveTitle"),
    description: t("rateCardEditPage.confirm.leaveDescription"),
    confirmText: t("rateCardEditPage.confirm.leaveAction"),
  });
});
</script>

<template>
  <CrudPageLayout
    :title="detail?.name ?? $t('rateCardEditPage.title')"
    :loading="store.detailLoading"
    :error="store.detailError?.message"
    :empty="!detail"
    content-class="space-y-5"
  >
    <template #actions>
      <Button v-if="capabilities?.canCreateVersion" variant="outline" class="w-full sm:w-auto" @click="openVersionEditor()">
        <Plus class="h-4 w-4" />{{ $t("rateCardEditPage.actions.createVersion") }}
      </Button>
      <Button variant="outline" class="w-full sm:w-auto" @click="back"><ArrowLeft class="h-4 w-4" />{{ $t("common.back") }}</Button>
    </template>
    <template #loading><div class="flex items-center justify-center py-20 text-gray-500"><Loader2 class="h-5 w-5 animate-spin" /></div></template>

    <template v-if="detail && editor">
      <section class="space-y-4 border-y border-border bg-background py-5">
        <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
          <div><RateCardStatusBadges :card="detail" /><p class="mt-2 text-xs text-muted-foreground">{{ $t(`modelKinds.${detail.model_kind}`) }} · {{ detail.currency_code }}</p></div>
          <div class="flex flex-col gap-2 sm:flex-row">
            <Button v-if="capabilities?.canArchive" variant="outline" :disabled="store.mutationLoading" @click="archiveCard"><Archive class="h-4 w-4" />{{ $t("rateCardEditPage.actions.archive") }}</Button>
            <Button v-if="capabilities?.canDelete" variant="ghost" class="text-gray-500 hover:text-red-600" :disabled="store.mutationLoading" @click="deleteCard"><Trash2 class="h-4 w-4" />{{ $t("common.delete") }}</Button>
          </div>
        </div>
        <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <div><Label for="rate-card-edit-name">{{ $t("rateCardNewPage.name") }}</Label><Input id="rate-card-edit-name" v-model="metadata.name" class="mt-1.5" maxlength="120" /></div>
          <div><Label for="rate-card-edit-description">{{ $t("rateCardNewPage.description") }}</Label><Input id="rate-card-edit-description" v-model="metadata.description" class="mt-1.5" maxlength="1000" /></div>
        </div>
        <div class="flex justify-end"><Button :disabled="!metadataDirty || store.mutationLoading || !metadata.name.trim()" @click="saveMetadata"><Save class="h-4 w-4" />{{ $t("rateCardEditPage.actions.saveMetadata") }}</Button></div>
      </section>

      <section data-rate-card-current class="space-y-4 rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
        <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
          <div>
            <h2 class="text-base font-semibold text-gray-900">{{ $t("rateCardEditPage.timeline.currentTitle") }}</h2>
            <p class="mt-1 text-sm text-gray-500">{{ $t("rateCardEditPage.timeline.currentHint") }}</p>
          </div>
          <Button v-if="currentVersion && capabilities?.canCreateVersion" variant="outline" size="sm" @click="openVersionEditor(currentVersion.id)">
            <Copy class="h-4 w-4" />{{ $t("rateCardEditPage.timeline.reuse") }}
          </Button>
        </div>
        <RateCardVersionPreview v-if="currentVersion" :version="currentVersion" :currency="detail.currency_code" />
        <div v-else class="rounded-lg border border-dashed border-gray-200 px-4 py-8 text-center text-sm text-gray-500">
          {{ $t("rateCardEditPage.timeline.noCurrent") }}
        </div>
        <div v-if="capabilities?.canCreateVersion" class="flex justify-end">
          <Button @click="openVersionEditor()"><Plus class="h-4 w-4" />{{ $t("rateCardEditPage.actions.createVersion") }}</Button>
        </div>
      </section>

      <section v-if="editorOpen" data-rate-card-editor class="space-y-4">
        <div class="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
          <h2 class="text-base font-semibold text-gray-900">{{ $t("rateCardEditPage.editor.title") }}</h2>
          <div class="flex flex-col gap-2 sm:flex-row">
            <Button variant="outline" size="sm" @click="togglePreview">
              <EyeOff v-if="previewOpen" class="h-4 w-4" /><Eye v-else class="h-4 w-4" />
              {{ $t(previewOpen ? "rateCardEditPage.timeline.hidePreview" : "rateCardEditPage.timeline.showPreview") }}
            </Button>
            <Button variant="ghost" size="sm" @click="hideEditor">{{ $t("rateCardEditPage.timeline.hideEditor") }}</Button>
          </div>
        </div>
        <RateCardVersionEditor v-model="editor" :model-kind="detail.model_kind" :disabled="store.mutationLoading || detail.state === 'ARCHIVED'" />
        <div v-if="editorIssues.length" role="alert" class="border-y border-destructive/20 bg-destructive/5 py-4 text-sm text-destructive">
          <p class="font-semibold">{{ $t("rateCardEditPage.editor.validationTitle") }}</p>
          <ul class="mt-2 space-y-1"><li v-for="issue in editorIssues" :key="`${issue.path}:${issue.code}`"><span class="font-mono">{{ issue.path }}</span>: {{ issue.message }}</li></ul>
        </div>
        <div class="flex justify-end"><Button :disabled="store.mutationLoading || !capabilities?.canCreateVersion" @click="saveVersion"><Loader2 v-if="store.mutationLoading" class="h-4 w-4 animate-spin" /><Save v-else class="h-4 w-4" />{{ $t("rateCardEditPage.actions.createVersion") }}</Button></div>

        <div v-if="previewOpen" data-rate-card-preview>
          <RateCardPreviewPanel
            :model-kind="detail.model_kind"
            :versions="detail.versions"
            :loading="store.previewLoading"
            :error="store.previewError?.message ?? null"
            :result="store.preview"
            @preview="runPricingPreview"
            @cancel="store.cancelPreview"
          />
        </div>
      </section>

      <RateCardTimeline :detail="detail" :busy="store.mutationLoading" @reuse-version="reuseVersion" @cancel-version="cancelVersion" />

      <p v-if="store.mutationError" role="alert" class="border-y border-destructive/20 bg-destructive/5 py-4 text-sm text-destructive">{{ store.mutationError.message }}</p>
    </template>
  </CrudPageLayout>
</template>
