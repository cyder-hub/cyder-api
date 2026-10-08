<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { onBeforeRouteLeave, useRoute, useRouter } from "vue-router";
import { Archive, ArrowLeft, Loader2, Plus, RefreshCw, Save } from "lucide-vue-next";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import {
  cancelPricingScheduleVersion, previewPricingScheduleDraft, previewPricingScheduleVersion,
  publishPricingSchedule, updatePricingSchedule,
} from "@/services/pricingSchedules";
import type { PricingSchedulePreview, PricingScheduleVersion } from "@/services/types/pricingSchedules";
import { confirm } from "@/services/uiFeedback";
import { usePricingScheduleStore } from "@/store/pricingScheduleStore";
import { formatTimestamp } from "@/utils/datetime";
import PricingScheduleEditor from "./components/PricingScheduleEditor.vue";
import { createScheduleDraft, toSchedulePayload, type ScheduleDraft } from "./composables/scheduleEditor";
import {
  committedScheduleId, isScheduleRevisionConflict, localDateTime, parseLocalDateTime,
  scheduleDraftFromVersion, scheduleFailureMessage, scheduleVersionPhase,
} from "./composables/schedulePageState";

const route = useRoute();
const router = useRouter();
const { t } = useI18n();
const store = usePricingScheduleStore();
const id = computed(() => Number(route.params.id));
const detail = computed(() => store.detail?.id === id.value ? store.detail : null);
const editor = ref<InstanceType<typeof PricingScheduleEditor> | null>(null);
const draft = ref<ScheduleDraft | null>(null);
const baseline = ref("");
const versionOpen = ref(false);
const versionSource = ref<number | null>(null);
const effectiveFrom = ref("");
const metadata = ref({ name_key: "", name: "", description: "" });
const metadataBaseline = ref("");
const busy = ref(false);
const actionError = ref<string | null>(null);
const committedMutation = ref(route.query.saved === "1");
const conflict = ref(false);
const preview = ref<PricingSchedulePreview | null>(null);
const previewLoading = ref(false);
const previewError = ref<string | null>(null);
const versionPreview = ref<PricingSchedulePreview | null>(null);
const versionPreviewAt = ref(localDateTime(Date.now()));
const versionPreviewError = ref<string | null>(null);
const versionPreviewLoading = ref(false);
const sortedVersions = computed(() => [...(detail.value?.versions ?? [])].sort((a, b) => b.version_no - a.version_no));
const effectiveVersionNumber = computed(() => detail.value?.versions.find((version) => version.id === detail.value?.effective_version_id)?.version_no ?? null);
const referencePhases = ["CURRENT", "FUTURE", "HISTORICAL"] as const;
const sourceVersion = computed(() => detail.value?.versions.find((version) => version.id === versionSource.value) ?? null);
const draftDirty = computed(() => versionOpen.value && draft.value !== null && JSON.stringify({ draft: draft.value, effectiveFrom: effectiveFrom.value }) !== baseline.value);
const metadataDirty = computed(() => JSON.stringify(metadata.value) !== metadataBaseline.value);
const groupedReferences = computed(() => ({
  CURRENT: detail.value?.referencing_rate_cards.filter((item) => item.phase === "CURRENT") ?? [],
  FUTURE: detail.value?.referencing_rate_cards.filter((item) => item.phase === "FUTURE") ?? [],
  HISTORICAL: detail.value?.referencing_rate_cards.filter((item) => item.phase === "HISTORICAL") ?? [],
}));

function resetMetadata(): void {
  if (!detail.value) return;
  metadata.value = { name_key: detail.value.name_key, name: detail.value.name, description: detail.value.description ?? "" };
  metadataBaseline.value = JSON.stringify(metadata.value);
}
async function load(reset = true): Promise<void> {
  if (!Number.isSafeInteger(id.value) || id.value <= 0) return;
  const loaded = await store.loadDetail(id.value);
  if (route.query.saved === "1") actionError.value = t("pricingSchedulePage.savedSyncFailed");
  if (loaded && reset) { resetMetadata(); versionOpen.value = false; draft.value = null; }
}
async function refresh(): Promise<void> {
  const loaded = await store.loadDetail(id.value);
  if (loaded) { conflict.value = false; actionError.value = t("pricingSchedulePage.refreshed"); }
}
function openVersion(version?: PricingScheduleVersion): void {
  if (!detail.value) return;
  const base = version ?? detail.value.versions.find((item) => item.id === detail.value?.effective_version_id) ?? [...detail.value.versions].sort((a, b) => b.version_no - a.version_no)[0];
  draft.value = base ? scheduleDraftFromVersion(detail.value, base) : createScheduleDraft();
  draft.value.name = detail.value.name;
  draft.value.description = detail.value.description ?? "";
  versionSource.value = base?.id ?? null;
  effectiveFrom.value = localDateTime(Date.now() + 60_000);
  baseline.value = JSON.stringify({ draft: draft.value, effectiveFrom: effectiveFrom.value });
  actionError.value = null; preview.value = null; previewError.value = null; conflict.value = false;
  versionOpen.value = true;
}
async function closeVersion(): Promise<void> {
  if (draftDirty.value && !(await confirm({ title: t("pricingSchedulePage.leaveTitle"), description: t("pricingSchedulePage.leaveDescription"), confirmText: t("pricingSchedulePage.discard") }))) return;
  versionOpen.value = false; draft.value = null; actionError.value = null;
}
async function readCommitted(cause: unknown): Promise<boolean> {
  if (committedScheduleId(cause) !== id.value) return false;
  committedMutation.value = true;
  versionOpen.value = false; draft.value = null; conflict.value = false;
  try { await load(); actionError.value = t(store.detailError ? "pricingSchedulePage.savedReadFailed" : "pricingSchedulePage.savedSyncFailed"); }
  catch { actionError.value = t("pricingSchedulePage.savedReadFailed"); }
  return true;
}
async function saveVersion(): Promise<void> {
  if (!detail.value || !draft.value || busy.value || detail.value.archived_at !== null) return;
  const payload = editor.value?.payload();
  const timestamp = parseLocalDateTime(effectiveFrom.value);
  actionError.value = timestamp === null ? t("pricingSchedulePage.effectiveError") : null;
  if (!payload || timestamp === null) return;
  busy.value = true; conflict.value = false;
  try {
    const updated = await publishPricingSchedule(detail.value.id, { expected_revision: detail.value.revision, effective_from: timestamp, payload });
    store.setDetail(updated); versionOpen.value = false; draft.value = null; actionError.value = null;
  } catch (cause) {
    if (await readCommitted(cause)) return;
    conflict.value = isScheduleRevisionConflict(cause);
    actionError.value = conflict.value ? t("pricingSchedulePage.conflict") : scheduleFailureMessage(cause, t("pricingSchedulePage.publishFailed"));
  } finally { busy.value = false; }
}
async function saveMetadata(): Promise<void> {
  if (!detail.value || busy.value || detail.value.archived_at !== null) return;
  if (!/^[a-z0-9_-]{1,64}$/.test(metadata.value.name_key) || !metadata.value.name.trim()) { actionError.value = t("pricingSchedulePage.keyError"); return; }
  busy.value = true; conflict.value = false; actionError.value = null;
  try {
    const updated = await updatePricingSchedule(detail.value.id, { expected_revision: detail.value.revision, name_key: metadata.value.name_key, name: metadata.value.name, description: metadata.value.description || null, archive: false });
    store.setDetail(updated); resetMetadata();
    if (draft.value) {
      const previous = JSON.parse(baseline.value) as { draft: ScheduleDraft; effectiveFrom: string };
      previous.draft.name = updated.name;
      previous.draft.description = updated.description ?? "";
      baseline.value = JSON.stringify(previous);
      draft.value.name = updated.name;
      draft.value.description = updated.description ?? "";
    }
  } catch (cause) { if (await readCommitted(cause)) return; conflict.value = isScheduleRevisionConflict(cause); actionError.value = conflict.value ? t("pricingSchedulePage.conflict") : scheduleFailureMessage(cause, t("pricingSchedulePage.updateFailed")); }
  finally { busy.value = false; }
}
async function archive(): Promise<void> {
  if (!detail.value || busy.value || detail.value.archived_at !== null) return;
  if (!(await confirm({ title: t("pricingSchedulePage.archiveTitle"), description: t("pricingSchedulePage.archiveDescription"), confirmText: t("pricingSchedulePage.archive") }))) return;
  busy.value = true; conflict.value = false; actionError.value = null;
  try {
    const updated = await updatePricingSchedule(detail.value.id, { expected_revision: detail.value.revision, name_key: detail.value.name_key, name: detail.value.name, description: detail.value.description, archive: true });
    store.setDetail(updated); resetMetadata(); versionOpen.value = false;
  } catch (cause) { if (await readCommitted(cause)) return; conflict.value = isScheduleRevisionConflict(cause); actionError.value = conflict.value ? t("pricingSchedulePage.conflict") : scheduleFailureMessage(cause, t("pricingSchedulePage.archiveFailed")); }
  finally { busy.value = false; }
}
async function cancelVersion(version: PricingScheduleVersion): Promise<void> {
  if (!detail.value || busy.value || version.id !== detail.value.future_version_id) return;
  if (!(await confirm({ title: t("pricingSchedulePage.cancelTitle"), description: t("pricingSchedulePage.cancelDescription"), confirmText: t("pricingSchedulePage.cancelVersion") }))) return;
  busy.value = true; conflict.value = false; actionError.value = null;
  try {
    const updated = await cancelPricingScheduleVersion(detail.value.id, version.id, detail.value.revision, t("pricingSchedulePage.cancelReason"));
    store.setDetail(updated);
  } catch (cause) { if (await readCommitted(cause)) return; conflict.value = isScheduleRevisionConflict(cause); actionError.value = conflict.value ? t("pricingSchedulePage.conflict") : scheduleFailureMessage(cause, t("pricingSchedulePage.cancelFailed")); }
  finally { busy.value = false; }
}
async function requestDraftPreview(pricingAt: number): Promise<void> {
  if (!draft.value) return;
  const payload = toSchedulePayload(draft.value);
  if (!payload) return;
  previewLoading.value = true; previewError.value = null; preview.value = null;
  try { preview.value = await previewPricingScheduleDraft(pricingAt, payload); }
  catch (cause) { previewError.value = scheduleFailureMessage(cause, t("pricingSchedulePage.previewFailed")); }
  finally { previewLoading.value = false; }
}
async function requestVersionPreview(version: PricingScheduleVersion): Promise<void> {
  const timestamp = parseLocalDateTime(versionPreviewAt.value);
  if (timestamp === null) { versionPreviewError.value = t("pricingSchedulePage.effectiveError"); return; }
  versionPreviewLoading.value = true; versionPreviewError.value = null; versionPreview.value = null;
  try { versionPreview.value = await previewPricingScheduleVersion(timestamp, version.id); }
  catch (cause) { versionPreviewError.value = scheduleFailureMessage(cause, t("pricingSchedulePage.previewFailed")); }
  finally { versionPreviewLoading.value = false; }
}
watch(id, () => void load());
onMounted(() => void load());
onBeforeUnmount(() => store.stop());
onBeforeRouteLeave(async () => !draftDirty.value && !metadataDirty.value || confirm({ title: t("pricingSchedulePage.leaveTitle"), description: t("pricingSchedulePage.leaveDescription"), confirmText: t("pricingSchedulePage.discard") }));
</script>

<template>
  <CrudPageLayout :title="detail?.name ?? $t('pricingSchedulePage.editTitle')" :loading="store.detailLoading" :error="store.detailError && committedMutation ? $t('pricingSchedulePage.savedReadFailed') : store.detailError" :empty="!detail" content-class="space-y-5">
    <template #actions><Button v-if="detail && detail.archived_at === null" variant="outline" @click="openVersion()"><Plus />{{ $t("pricingSchedulePage.publishVersion") }}</Button><Button variant="outline" @click="router.push({ name: RouteName.PricingSchedule })"><ArrowLeft />{{ $t("common.back") }}</Button></template>
    <template #loading><div class="flex justify-center py-16"><Loader2 class="animate-spin" /></div></template>
    <template #error="{ error: pageError }"><p role="alert" class="rounded-xl border border-red-200 bg-red-50 p-4 text-sm text-red-700">{{ pageError }}<Button class="ml-3" variant="outline" @click="load(false)">{{ $t("common.retry") }}</Button></p></template>
    <template v-if="detail">
      <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
        <div class="flex flex-wrap items-start justify-between gap-3"><div><h2 class="text-base font-semibold">{{ $t("pricingSchedulePage.metadata") }}</h2><p class="mt-1 text-sm text-gray-500">{{ $t("pricingSchedulePage.revision") }} {{ detail.revision }} · {{ $t("pricingSchedulePage.updated") }} {{ formatTimestamp(detail.updated_at) }}</p></div><Badge v-if="detail.archived_at !== null" variant="secondary">{{ $t("pricingSchedulePage.archived") }}</Badge></div>
        <div class="mt-4 grid gap-4 sm:grid-cols-2"><div><Label for="schedule-meta-name">{{ $t("pricingScheduleEditor.name") }}</Label><Input id="schedule-meta-name" v-model="metadata.name" class="mt-1.5" :disabled="detail.archived_at !== null" /></div><div><Label for="schedule-meta-key">{{ $t("pricingSchedulePage.nameKey") }}</Label><Input id="schedule-meta-key" v-model="metadata.name_key" class="mt-1.5 font-mono" :disabled="detail.archived_at !== null" /></div><div class="sm:col-span-2"><Label for="schedule-meta-description">{{ $t("pricingScheduleEditor.description") }}</Label><Textarea id="schedule-meta-description" v-model="metadata.description" class="mt-1.5" :disabled="detail.archived_at !== null" /></div></div>
        <div v-if="detail.archived_at === null" class="mt-4 flex flex-wrap justify-end gap-2"><Button variant="outline" :disabled="busy" @click="archive"><Archive />{{ $t("pricingSchedulePage.archive") }}</Button><Button :disabled="busy || !metadataDirty" @click="saveMetadata"><Save />{{ $t("pricingSchedulePage.saveMetadata") }}</Button></div>
      </section>
      <div v-if="actionError" role="alert" class="rounded-xl border border-red-200 bg-red-50 p-4 text-sm text-red-700"><p>{{ actionError }}</p><Button v-if="conflict" variant="outline" class="mt-2" @click="refresh"><RefreshCw />{{ $t("pricingSchedulePage.refreshRevision") }}</Button></div>
      <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
        <div class="flex flex-wrap items-center justify-between gap-3"><div><h2 class="text-base font-semibold">{{ $t("pricingSchedulePage.timeline") }}</h2><p class="mt-1 text-sm text-gray-500">{{ $t("pricingSchedulePage.timelineHelp") }}</p></div><span class="text-sm text-gray-500">{{ $t("pricingSchedulePage.current") }}: {{ effectiveVersionNumber ? `#${effectiveVersionNumber}` : $t("pricingSchedulePage.none") }}</span></div>
        <div class="mt-4 grid gap-3 lg:grid-cols-2"><article v-for="version in sortedVersions" :key="version.id" :data-schedule-version="version.id" class="rounded-lg border border-gray-200 p-3 sm:p-4"><div class="flex flex-wrap items-center justify-between gap-2"><h3 class="font-medium">{{ $t("pricingSchedulePage.version") }} #{{ version.version_no }}</h3><Badge variant="secondary">{{ $t(`pricingSchedulePage.phases.${scheduleVersionPhase(detail, version)}`) }}</Badge></div><p class="mt-1 text-xs text-gray-500">{{ $t("pricingSchedulePage.effectiveFrom") }} {{ formatTimestamp(version.effective_from) }} · {{ version.payload.timezone }}</p><p class="mt-2 text-sm text-gray-700">{{ version.payload.rules.map(rule => `${rule.name}: ${rule.intervals.map(interval => `${String(Math.floor(interval.start_minute / 60)).padStart(2, '0')}:${String(interval.start_minute % 60).padStart(2, '0')}–${String(Math.floor(interval.end_minute / 60)).padStart(2, '0')}:${String(interval.end_minute % 60).padStart(2, '0')}`).join(', ')}`).join(' · ') }}</p><p class="mt-2 text-xs text-gray-500">{{ $t("pricingSchedulePage.dateCounts", { include: version.payload.include_dates.length, exclude: version.payload.exclude_dates.length }) }}</p><div class="mt-3 flex flex-wrap gap-2"><Button variant="outline" size="sm" :disabled="detail.archived_at !== null" @click="openVersion(version)">{{ $t("pricingSchedulePage.reuseVersion") }}</Button><Button variant="outline" size="sm" :disabled="versionPreviewLoading" @click="requestVersionPreview(version)">{{ $t("pricingSchedulePage.previewVersion") }}</Button><Button v-if="version.id === detail.future_version_id && version.cancelled_at === null" variant="outline" size="sm" :disabled="busy" @click="cancelVersion(version)">{{ $t("pricingSchedulePage.cancelVersion") }}</Button></div><p v-if="version.cancellation_reason" class="mt-2 text-xs text-gray-500">{{ version.cancellation_reason }}</p></article></div>
        <div class="mt-4 flex flex-wrap items-end gap-2"><div class="min-w-56 sm:max-w-xs"><Label for="version-preview-at">{{ $t("pricingScheduleEditor.previewAt") }}</Label><Input id="version-preview-at" v-model="versionPreviewAt" type="datetime-local" class="mt-1.5" /></div><p class="text-xs text-gray-500">{{ $t("pricingSchedulePage.versionPreviewHelp") }}</p></div>
        <p v-if="versionPreviewError" role="alert" class="mt-2 text-sm text-red-700">{{ versionPreviewError }}</p><div v-if="versionPreview" data-version-preview class="mt-3 rounded-md bg-gray-50 p-3 text-sm"><p>{{ versionPreview.local_datetime }} · {{ versionPreview.timezone }}</p><p>{{ $t(`pricingScheduleEditor.previewReasons.${versionPreview.reason}`) }} · {{ versionPreview.matched ? $t("pricingScheduleEditor.matched") : $t("pricingScheduleEditor.notMatched") }}</p><p>{{ $t("pricingSchedulePage.version") }} #{{ detail.versions.find(version => version.id === versionPreview?.version_id)?.version_no ?? versionPreview.version_id }}</p></div>
      </section>
      <section v-if="versionOpen && draft" data-schedule-version-editor class="space-y-4"><div class="flex flex-wrap items-center justify-between gap-2"><div><h2 class="text-lg font-semibold">{{ $t("pricingSchedulePage.publishVersion") }}</h2><p class="text-sm text-gray-500">{{ $t("pricingSchedulePage.sourceVersion", { version: sourceVersion?.version_no ?? '—' }) }}</p></div><Button variant="outline" @click="closeVersion">{{ $t("pricingSchedulePage.closeEditor") }}</Button></div><div class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5"><Label for="schedule-version-effective">{{ $t("pricingSchedulePage.effectiveFrom") }}</Label><Input id="schedule-version-effective" v-model="effectiveFrom" type="datetime-local" class="mt-1.5 max-w-xs" /><p class="mt-1 text-xs text-gray-500">{{ $t("pricingSchedulePage.effectiveHelp") }}</p></div><PricingScheduleEditor ref="editor" v-model="draft" metadata-readonly :preview="preview" :preview-loading="previewLoading" :preview-error="previewError" @preview-requested="requestDraftPreview" /><div class="flex justify-end"><Button :disabled="busy" @click="saveVersion"><Loader2 v-if="busy" class="animate-spin" /><Save v-else />{{ $t("pricingSchedulePage.publishVersion") }}</Button></div></section>
      <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5"><h2 class="text-base font-semibold">{{ $t("pricingSchedulePage.referencesTitle") }}</h2><p class="mt-1 text-sm text-gray-500">{{ $t("pricingSchedulePage.referencesHelp") }}</p><div class="mt-4 grid gap-4 lg:grid-cols-3"><div v-for="phase in referencePhases" :key="phase" class="min-w-0 rounded-lg border border-gray-200 p-3"><h3 class="text-sm font-medium">{{ $t(`pricingSchedulePage.referencePhases.${phase}`) }} · {{ groupedReferences[phase].length }}</h3><p v-if="!groupedReferences[phase].length" class="mt-2 text-sm text-gray-500">{{ $t("pricingSchedulePage.none") }}</p><ul v-else class="mt-2 space-y-2"><li v-for="reference in groupedReferences[phase]" :key="reference.version_id" class="text-sm"><RouterLink class="font-medium text-gray-900 underline underline-offset-2" :to="{ name: RouteName.RateCardEdit, params: { id: reference.rate_card_id } }">{{ reference.rate_card_name }}</RouterLink><span class="text-gray-500"> · #{{ reference.version_no }}</span><Badge v-if="reference.rate_card_archived_at !== null" variant="secondary" class="ml-1">{{ $t("pricingSchedulePage.archived") }}</Badge></li></ul></div></div></section>
    </template>
  </CrudPageLayout>
</template>
