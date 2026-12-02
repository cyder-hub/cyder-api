<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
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
import { Skeleton } from "@/components/ui/skeleton";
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
  scheduleDraftFromVersion, scheduleFailureMessage, scheduleVersionPhase, sortScheduleVersions, scheduleEditingBase, scheduleVersionEffectiveFrom, normalizedScheduleName,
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
const metadata = ref({ name: "", description: "" });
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
const sortedVersions = computed(() => sortScheduleVersions(detail.value?.versions ?? []));
const effectiveVersionTime = computed(() => detail.value ? scheduleVersionEffectiveFrom(detail.value, detail.value.effective_version_id) : null);
const versionPreviewEffectiveFrom = computed(() => detail.value ? scheduleVersionEffectiveFrom(detail.value, versionPreview.value?.version_id ?? null) : null);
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
  metadata.value = { name: detail.value.name, description: detail.value.description ?? "" };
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
  const base = version ?? scheduleEditingBase(detail.value);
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
  if (normalizedScheduleName(metadata.value.name) === null) { actionError.value = t("pricingScheduleEditor.errors.name"); return; }
  busy.value = true; conflict.value = false; actionError.value = null;
  try {
    const updated = await updatePricingSchedule(detail.value.id, { expected_revision: detail.value.revision, name: normalizedScheduleName(metadata.value.name)!, description: metadata.value.description || null, archive: false });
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
    const updated = await updatePricingSchedule(detail.value.id, { expected_revision: detail.value.revision, name: detail.value.name, description: detail.value.description, archive: true });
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
  <CrudPageLayout
    :title="detail?.name ?? $t('pricingSchedulePage.editTitle')"
    :loading="store.detailLoading && !detail"
    :error="store.detailError && committedMutation ? $t('pricingSchedulePage.savedReadFailed') : store.detailError"
    :empty="!store.detailLoading && !detail"
    content-class="space-y-4"
  >
    <template #actions>
      <div class="flex flex-wrap items-center gap-2">
        <Button variant="outline" @click="router.push({ name: RouteName.PricingSchedule })">
          <ArrowLeft class="h-4 w-4" />{{ $t("common.back") }}
        </Button>
        <Button v-if="detail && detail.archived_at === null" @click="openVersion()">
          <Plus class="h-4 w-4" />{{ $t("pricingSchedulePage.publishVersion") }}
        </Button>
      </div>
    </template>
    <template #loading>
      <div class="space-y-4">
        <div class="rounded-xl border border-gray-200/80 bg-white p-5 space-y-3">
          <Skeleton class="h-5 w-36" />
          <Skeleton class="h-10 w-full rounded-md" />
          <Skeleton class="h-20 w-full rounded-md" />
        </div>
        <div class="rounded-xl border border-gray-200/80 bg-white p-5 space-y-3">
          <Skeleton class="h-5 w-40" />
          <div class="grid gap-3 lg:grid-cols-2">
            <Skeleton class="h-32 w-full rounded-lg" />
            <Skeleton class="h-32 w-full rounded-lg" />
          </div>
        </div>
      </div>
    </template>
    <template #error="{ error: pageError }">
      <div role="alert" class="rounded-xl border border-red-200 bg-red-50 p-4 text-sm text-red-700">
        <p>{{ pageError }}</p>
        <Button class="mt-3" variant="outline" size="sm" @click="load(false)">{{ $t("common.retry") }}</Button>
      </div>
    </template>
    <template v-if="detail">
      <section class="rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
        <div class="flex flex-wrap items-start justify-between gap-3">
          <div>
            <h2 class="text-sm font-semibold text-gray-900">{{ $t("pricingSchedulePage.metadata") }}</h2>
            <p class="mt-1 text-xs text-gray-500">
              {{ $t("pricingSchedulePage.revision") }} {{ detail.revision }} · {{ $t("pricingSchedulePage.updated") }} {{ formatTimestamp(detail.updated_at) }}
            </p>
          </div>
          <Badge v-if="detail.archived_at !== null" variant="outline" class="border-gray-200 bg-gray-100 text-gray-600">
            {{ $t("pricingSchedulePage.archived") }}
          </Badge>
        </div>
        <div class="mt-4 grid gap-4 sm:grid-cols-2">
          <div>
            <Label for="schedule-meta-name" class="text-gray-700">{{ $t("pricingScheduleEditor.name") }}</Label>
            <Input id="schedule-meta-name" v-model="metadata.name" class="mt-1.5" :disabled="detail.archived_at !== null" />
          </div>
          <div class="sm:col-span-2">
            <Label for="schedule-meta-description" class="text-gray-700">{{ $t("pricingScheduleEditor.description") }}</Label>
            <Textarea id="schedule-meta-description" v-model="metadata.description" class="mt-1.5" :disabled="detail.archived_at !== null" />
          </div>
        </div>
        <div v-if="detail.archived_at === null" class="mt-4 flex flex-wrap justify-end gap-2 border-t border-gray-100 pt-4">
          <Button variant="outline" size="sm" :disabled="busy" @click="archive">
            <Archive class="h-3.5 w-3.5" />{{ $t("pricingSchedulePage.archive") }}
          </Button>
          <Button size="sm" :disabled="busy || !metadataDirty" @click="saveMetadata">
            <Save class="h-3.5 w-3.5" />{{ $t("pricingSchedulePage.saveMetadata") }}
          </Button>
        </div>
      </section>

      <div v-if="actionError" role="alert" class="rounded-xl border border-red-200 bg-red-50/80 p-4 text-sm text-red-700">
        <p>{{ actionError }}</p>
        <Button v-if="conflict" variant="outline" size="sm" class="mt-2 bg-white" @click="refresh">
          <RefreshCw class="h-3.5 w-3.5" />{{ $t("pricingSchedulePage.refreshRevision") }}
        </Button>
      </div>

      <section class="rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div class="flex items-center gap-1.5">
            <h2 class="text-sm font-semibold text-gray-900">{{ $t("pricingSchedulePage.timeline") }}</h2>
            <HelpHint :label="$t('common.details')" :content="$t('pricingSchedulePage.timelineHelp')" />
          </div>
          <span class="font-mono text-xs text-gray-500">
            {{ $t("pricingSchedulePage.current") }}: {{ effectiveVersionTime !== null ? formatTimestamp(effectiveVersionTime) : $t("pricingSchedulePage.none") }}
          </span>
        </div>
        <div class="mt-4 grid gap-3 lg:grid-cols-2">
          <article
            v-for="version in sortedVersions"
            :key="version.id"
            :data-schedule-version="version.id"
            class="rounded-xl border border-gray-200/80 bg-gray-50/40 p-4"
          >
            <div class="flex flex-wrap items-center justify-between gap-2">
              <h3 class="text-sm font-semibold text-gray-900">{{ $t("pricingSchedulePage.version") }}</h3>
              <Badge
                :class="
                  scheduleVersionPhase(detail, version) === 'CURRENT'
                    ? 'border-emerald-200 bg-emerald-50 text-emerald-700'
                    : scheduleVersionPhase(detail, version) === 'FUTURE'
                      ? 'border-amber-200 bg-amber-50 text-amber-800'
                      : scheduleVersionPhase(detail, version) === 'CANCELLED'
                        ? 'border-red-200 bg-red-50 text-red-700'
                        : 'border-gray-200 bg-gray-100 text-gray-600'
                "
                class="gap-1.5 font-medium"
              >
                <span
                  class="h-1.5 w-1.5 shrink-0 rounded-full"
                  :class="
                    scheduleVersionPhase(detail, version) === 'CURRENT'
                      ? 'bg-emerald-500'
                      : scheduleVersionPhase(detail, version) === 'FUTURE'
                        ? 'bg-amber-500'
                        : scheduleVersionPhase(detail, version) === 'CANCELLED'
                          ? 'bg-red-500'
                          : 'bg-gray-400'
                  "
                />
                {{ $t(`pricingSchedulePage.phases.${scheduleVersionPhase(detail, version)}`) }}
              </Badge>
            </div>
            <p class="mt-1.5 font-mono text-xs text-gray-500">
              {{ $t("pricingSchedulePage.effectiveFrom") }} {{ formatTimestamp(version.effective_from) }} · {{ version.payload.timezone }}
            </p>
            <p class="mt-2 text-xs leading-5 text-gray-700">
              {{ version.payload.rules.map(rule => `${rule.name}: ${rule.intervals.map(interval => `${String(Math.floor(interval.start_minute / 60)).padStart(2, '0')}:${String(interval.start_minute % 60).padStart(2, '0')}–${String(Math.floor(interval.end_minute / 60)).padStart(2, '0')}:${String(interval.end_minute % 60).padStart(2, '0')}`).join(', ')}`).join(' · ') }}
            </p>
            <p class="mt-1.5 text-xs text-gray-500">
              {{ $t("pricingSchedulePage.dateCounts", { include: version.payload.include_dates.length, exclude: version.payload.exclude_dates.length }) }}
            </p>
            <div class="mt-3 flex flex-wrap gap-2 border-t border-gray-200/60 pt-3">
              <Button variant="outline" size="sm" class="bg-white" :disabled="detail.archived_at !== null" @click="openVersion(version)">
                {{ $t("pricingSchedulePage.reuseVersion") }}
              </Button>
              <Button variant="outline" size="sm" class="bg-white" :disabled="versionPreviewLoading" @click="requestVersionPreview(version)">
                {{ $t("pricingSchedulePage.previewVersion") }}
              </Button>
              <Button
                v-if="version.id === detail.future_version_id && version.cancelled_at === null"
                variant="outline"
                size="sm"
                class="border-red-200 bg-white text-red-700 hover:bg-red-50"
                :disabled="busy"
                @click="cancelVersion(version)"
              >
                {{ $t("pricingSchedulePage.cancelVersion") }}
              </Button>
            </div>
            <p v-if="version.cancellation_reason" class="mt-2 text-xs text-gray-500">{{ version.cancellation_reason }}</p>
          </article>
        </div>

        <div class="mt-4 flex flex-wrap items-end gap-2 border-t border-gray-100 pt-4">
          <div class="min-w-56 sm:max-w-xs">
            <Label for="version-preview-at" class="text-xs text-gray-700">{{ $t("pricingScheduleEditor.previewAt") }}</Label>
            <Input id="version-preview-at" v-model="versionPreviewAt" type="datetime-local" class="mt-1.5 font-mono text-sm" />
          </div>
          <HelpHint :label="$t('common.details')" :content="$t('pricingSchedulePage.versionPreviewHelp')" />
        </div>
        <p v-if="versionPreviewError" role="alert" class="mt-2 text-sm text-red-700">{{ versionPreviewError }}</p>
        <div v-if="versionPreview" data-version-preview class="mt-3 rounded-lg border border-gray-200/80 bg-gray-50/70 p-3 text-xs space-y-1">
          <p class="font-mono text-gray-900">{{ versionPreview.local_datetime }} · {{ versionPreview.timezone }}</p>
          <p class="text-gray-700">{{ $t(`pricingScheduleEditor.previewReasons.${versionPreview.reason}`) }} · {{ versionPreview.matched ? $t("pricingScheduleEditor.matched") : $t("pricingScheduleEditor.notMatched") }}</p>
          <p v-if="versionPreviewEffectiveFrom !== null" class="text-gray-500">{{ $t("pricingSchedulePage.effectiveFrom") }} {{ formatTimestamp(versionPreviewEffectiveFrom) }}</p>
        </div>
      </section>

      <section
        v-if="versionOpen && draft"
        data-schedule-version-editor
        class="space-y-4 rounded-xl border border-gray-300/90 bg-gray-50/40 p-4 sm:p-5"
      >
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 class="text-sm font-semibold text-gray-900">{{ $t("pricingSchedulePage.publishVersion") }}</h2>
            <p v-if="sourceVersion" class="mt-0.5 text-xs text-gray-500">
              {{ $t("pricingSchedulePage.sourceVersion", { version: formatTimestamp(sourceVersion.effective_from) }) }}
            </p>
          </div>
          <Button variant="outline" size="sm" class="bg-white" @click="closeVersion">{{ $t("pricingSchedulePage.closeEditor") }}</Button>
        </div>
        <div class="rounded-xl border border-gray-200/80 bg-white p-4">
          <div class="flex items-center gap-1.5">
            <Label for="schedule-version-effective" class="text-gray-700">{{ $t("pricingSchedulePage.effectiveFrom") }}</Label>
            <HelpHint :label="$t('common.details')" :content="$t('pricingSchedulePage.effectiveHelp')" />
          </div>
          <Input id="schedule-version-effective" v-model="effectiveFrom" type="datetime-local" class="mt-1.5 max-w-xs font-mono text-sm" />
        </div>
        <div class="rounded-xl border border-gray-200/80 bg-white p-4">
          <PricingScheduleEditor ref="editor" v-model="draft" metadata-readonly :preview="preview" :preview-loading="previewLoading" :preview-error="previewError" @preview-requested="requestDraftPreview" />
        </div>
        <div class="flex justify-end">
          <Button :disabled="busy" @click="saveVersion">
            <Loader2 v-if="busy" class="h-4 w-4 animate-spin" />
            <Save v-else class="h-4 w-4" />{{ $t("pricingSchedulePage.publishVersion") }}
          </Button>
        </div>
      </section>

      <section class="rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
        <div class="flex items-center gap-1.5">
          <h2 class="text-sm font-semibold text-gray-900">{{ $t("pricingSchedulePage.referencesTitle") }}</h2>
          <HelpHint :label="$t('common.details')" :content="$t('pricingSchedulePage.referencesHelp')" />
        </div>
        <div class="mt-4 grid gap-3 lg:grid-cols-3">
          <div v-for="phase in referencePhases" :key="phase" class="min-w-0 rounded-xl border border-gray-200/80 bg-gray-50/40 p-3.5">
            <h3 class="text-xs font-semibold uppercase tracking-wider text-gray-600">
              {{ $t(`pricingSchedulePage.referencePhases.${phase}`) }} · {{ groupedReferences[phase].length }}
            </h3>
            <p v-if="!groupedReferences[phase].length" class="mt-2 text-xs text-gray-500">{{ $t("pricingSchedulePage.none") }}</p>
            <ul v-else class="mt-2 space-y-2">
              <li v-for="reference in groupedReferences[phase]" :key="reference.version_id" class="text-xs">
                <RouterLink class="font-medium text-gray-900 underline underline-offset-2" :to="{ name: RouteName.RateCardEdit, params: { id: reference.rate_card_id } }">{{ reference.rate_card_name }}</RouterLink>
                <span class="font-mono text-gray-500"> · {{ formatTimestamp(reference.effective_from) }}</span>
              </li>
            </ul>
          </div>
        </div>
      </section>
    </template>
  </CrudPageLayout>
</template>
