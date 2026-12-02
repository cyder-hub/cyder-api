<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { RouteName } from "@/router/route-names";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { onBeforeRouteLeave, useRoute, useRouter } from "vue-router";
import { ArrowLeft, Calculator, Eye, EyeOff, Loader2, Plus, Save } from "lucide-vue-next";
import PriceSimulationDialog from "@/components/pricing/PriceSimulationDialog.vue";
import type { PriceSimulationTarget } from "@/services/priceSimulation";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import {
  cancelRateCardVersion,
  createRateCardVersion,
} from "@/services/rateCards";
import { confirm, toastController } from "@/services/uiFeedback";
import { useRateCardStore } from "@/store/rateCardStore";
import RateCardTimeline from "./components/RateCardTimeline.vue";
import RateCardVersionEditor from "./components/RateCardVersionEditor.vue";
import RateCardVersionPreview from "./components/RateCardVersionPreview.vue";
import {
  buildRateCardEditorSnapshot,
  buildRateCardLifecycleCapabilities,
} from "./composables/rateCardEditState";
import {
  buildPricingPayload,
  buildPricingStructure,
  createEmptyPricingEditor,
  hydratePricingEditor,
} from "./composables/pricingEditor";
import { buildRateCardRouteQuery, parseRateCardRouteQuery } from "./composables/rateCardListState";

const route = useRoute();
const router = useRouter();
const { t } = useI18n();
const store = useRateCardStore();
const editor = ref<ReturnType<typeof createEmptyPricingEditor> | null>(null);
const baseline = ref("");
const editorOpen = ref(false);
const previewOpen = ref(false);
const simulationOpen = ref(false);
const simulationMode = ref<"draft" | "current">("draft");
const simulationTarget = computed<PriceSimulationTarget | null>(() => {
  if (!detail.value) return null;
  if (simulationMode.value === "current") {
    const current = lifecycle.value?.currentVersion;
    if (!current) return null;
    return {
      kind: "DRAFT",
      scene: detail.value.scene,
      currency: detail.value.currency_code,
      scheduleId: current.schedule_id ?? null,
      pricing: current.pricing,
    };
  }
  if (!editor.value) return null;
  const structure = buildPricingStructure(editor.value, detail.value.scene);
  return { kind: "DRAFT", scene: detail.value.scene, currency: detail.value.currency_code, scheduleId: editor.value?.mode === "SCHEDULED" ? editor.value.scheduleId : null, pricing: structure.ok ? structure.pricing : null };
});

function openSimulation(mode: "draft" | "current"): void {
  simulationMode.value = mode;
  simulationOpen.value = true;
}
const issues = ref<{ path: string; code: string; message: string }[]>([]);
const id = computed(() => Number(route.params.id));
const detail = computed(() => store.detail);
const lifecycle = computed(() =>
  detail.value ? buildRateCardLifecycleCapabilities(detail.value) : null,
);
const dirty = computed(
  () =>
    editor.value !== null &&
    buildRateCardEditorSnapshot(editor.value) !== baseline.value,
);
const previewPayload = computed(() => {
  if (!editor.value || !detail.value) return null;
  const result = buildPricingPayload(editor.value, detail.value.scene);
  return result.ok ? result.pricing : null;
});

function resetEditor(): void {
  if (!detail.value) return;
  editor.value = createEmptyPricingEditor(detail.value.scene);
  baseline.value = buildRateCardEditorSnapshot(editor.value);
  issues.value = [];
}
async function load(): Promise<void> {
  const loaded = await store.loadDetail(id.value);
  if (loaded) resetEditor();
}
function openEditor(versionId?: number): void {
  if (!detail.value) return;
  const version = versionId
    ? detail.value.versions.find((candidate) => candidate.id === versionId)
    : undefined;
  editor.value = version
    ? hydratePricingEditor(version)
    : createEmptyPricingEditor(detail.value.scene);
  baseline.value = buildRateCardEditorSnapshot(editor.value);
  issues.value = [];
  editorOpen.value = true;
}
async function saveVersion(): Promise<void> {
  if (!detail.value || !editor.value || !lifecycle.value?.canCreateVersion)
    return;
  const built = buildPricingPayload(editor.value, detail.value.scene);
  if (!built.ok) {
    issues.value = built.issues;
    return;
  }
  try {
    const updated = await store.runDetailMutation(() =>
      createRateCardVersion(detail.value!.id, {

        expected_revision: detail.value!.revision,
        effective_from: built.effectiveFrom,
        schedule_id: built.scheduleId,
        pricing: built.pricing,
      }),
    );
    if (updated) {
      resetEditor();
      editorOpen.value = false;
      toastController.success(t("rateCardEditPage.messages.versionCreated"));
    }
  } catch {
    /* store exposes typed domain error */
  }
}
async function cancelVersion(versionId: number): Promise<void> {
  if (
    !detail.value ||
    !(await confirm({
      title: t("rateCardEditPage.confirm.cancelTitle"),
      description: t("rateCardEditPage.confirm.cancelDescription"),
      confirmText: t("rateCardEditPage.timeline.cancelFuture"),
    }))
  )
    return;
  try {
    await store.runDetailMutation(() =>
      cancelRateCardVersion(detail.value!.id, versionId, {
        expected_revision: detail.value!.revision,
        cancellation_reason: t("rateCardEditPage.confirm.cancelReason"),
      }),
    );
  } catch {
    /* store exposes error */
  }
}
async function hideEditor(): Promise<void> {
  if (
    dirty.value &&
    !(await confirm({
      title: t("rateCardEditPage.confirm.leaveTitle"),
      description: t("rateCardEditPage.confirm.leaveDescription"),
      confirmText: t("rateCardEditPage.confirm.leaveAction"),
    }))
  ) {
    return;
  }
  resetEditor();
  editorOpen.value = false;
}
function back(): void {
  if (route.query.returnRoute === RouteName.Model && typeof route.query.returnEdit === "string") {
    void router.push({ name: RouteName.Model, query: { edit: route.query.returnEdit } });
    return;
  }
  if (route.query.returnRoute === RouteName.RateCard) {
    const query = buildRateCardRouteQuery(parseRateCardRouteQuery({
      name: typeof route.query.returnName === "string" ? route.query.returnName : undefined,
      scene: typeof route.query.returnScene === "string" ? route.query.returnScene : undefined,
      currency: typeof route.query.returnCurrency === "string" ? route.query.returnCurrency : undefined,
    }));
    void router.push({ name: RouteName.RateCard, query });
    return;
  }
  void router.push({ name: RouteName.RateCard });
}
watch(dirty, (value) => store.markUnsavedChanges(value), { immediate: true });
watch(id, () => void load());
onMounted(() => void load());
onBeforeUnmount(() => store.stop());
onBeforeRouteLeave(
  async () =>
    !dirty.value ||
    confirm({
      title: t("rateCardEditPage.confirm.leaveTitle"),
      description: t("rateCardEditPage.confirm.leaveDescription"),
      confirmText: t("rateCardEditPage.confirm.leaveAction"),
    }),
);
</script>

<template>
  <CrudPageLayout
    :title="detail?.name ?? $t('rateCardEditPage.title')"
    :loading="store.detailLoading && !detail"
    :error="store.detailError?.message"
    :empty="!store.detailLoading && !detail"
    content-class="space-y-4"
  >
    <template #actions>
      <div class="flex flex-wrap items-center gap-2">
        <Button variant="outline" @click="back">
          <ArrowLeft class="h-4 w-4" />{{ $t("common.back") }}
        </Button>
        <Button
          v-if="lifecycle?.canCreateVersion"
          @click="openEditor()"
        >
          <Plus class="h-4 w-4" />{{ $t("rateCardEditPage.actions.createVersion") }}
        </Button>
      </div>
    </template>
    <template #loading>
      <div class="space-y-4">
        <div class="rounded-xl border border-gray-200/80 bg-white p-5 space-y-3">
          <div class="flex gap-2">
            <Skeleton class="h-5 w-24 rounded-md" />
            <Skeleton class="h-5 w-14 rounded-md" />
            <Skeleton class="h-5 w-20 rounded-full" />
          </div>
          <Skeleton class="h-4 w-72" />
        </div>
        <div class="rounded-xl border border-gray-200/80 bg-white p-5 space-y-3">
          <Skeleton class="h-5 w-40" />
          <Skeleton class="h-32 w-full rounded-lg" />
        </div>
      </div>
    </template>
    <template v-if="detail">
      <section class="rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
        <div
          class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between"
        >
          <div class="min-w-0 space-y-2">
            <div class="flex flex-wrap items-center gap-2">
              <h2 class="text-base font-semibold tracking-tight text-gray-900">
                {{ detail.name }}
              </h2>
              <Badge
                :class="
                  lifecycle?.currentVersion
                    ? 'border-emerald-200 bg-emerald-50 text-emerald-700'
                    : 'border-gray-200 bg-gray-100 text-gray-500'
                "
                class="gap-1.5 font-medium"
              >
                <span
                  class="h-1.5 w-1.5 shrink-0 rounded-full"
                  :class="lifecycle?.currentVersion ? 'bg-emerald-500' : 'bg-gray-400'"
                />
                {{
                  lifecycle?.currentVersion
                    ? $t("rateCardPage.status.current")
                    : $t("rateCardEditPage.timeline.noCurrent")
                }}
              </Badge>
              <Badge variant="outline" class="border-gray-200/80 bg-gray-50/80 font-medium text-gray-700">
                {{ $t(`modelCapabilities.items.${detail.scene}.label`) }}
              </Badge>
              <Badge variant="outline" class="border-gray-200/80 font-mono text-xs text-gray-700">
                {{ detail.currency_code }}
              </Badge>
            </div>
            <p class="text-sm text-gray-700">
              {{ detail.description || $t("rateCardEditPage.noDescription") }}
            </p>
            <p class="text-xs text-gray-500">
              {{ $t("rateCard.immutableIdentity") }}
            </p>
          </div>
          <Badge variant="outline" class="w-fit shrink-0 border-gray-200/80 bg-gray-50/60 font-mono text-xs text-gray-600">
            rev {{ detail.revision }}
          </Badge>
        </div>
      </section>

      <section
        data-rate-card-current
        class="space-y-4 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5"
      >
        <div
          class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between"
        >
          <div class="flex items-center gap-1.5">
            <h2 class="text-sm font-semibold text-gray-900">
              {{ $t("rateCardEditPage.timeline.currentTitle") }}
            </h2>
            <HelpHint :label="$t('common.details')" :content="$t('rateCardEditPage.timeline.currentHint')" />
          </div>
          <div class="flex flex-wrap items-center gap-2">
            <Button
              v-if="lifecycle?.currentVersion"
              variant="outline"
              size="sm"
              @click="openSimulation('current')"
            >
              <Calculator class="h-3.5 w-3.5" />{{ $t("priceSimulation.run") }}
            </Button>
            <Button
              v-if="lifecycle?.currentVersion && lifecycle.canCreateVersion"
              variant="outline"
              size="sm"
              @click="openEditor(lifecycle.currentVersion.id)"
            >
              {{ $t("rateCardEditPage.timeline.reuse") }}
            </Button>
          </div>
        </div>
        <RateCardVersionPreview
          v-if="lifecycle?.currentVersion"
          :version="lifecycle.currentVersion"
          :currency="detail.currency_code"
        />
        <p
          v-else
          class="rounded-xl border border-dashed border-gray-200 bg-gray-50/40 py-8 text-center text-sm text-gray-500"
        >
          {{ $t("rateCardEditPage.timeline.noCurrent") }}
        </p>
      </section>

      <section
        v-if="editorOpen && editor"
        class="space-y-4 rounded-xl border border-gray-300/90 bg-gray-50/40 p-4 sm:p-5"
      >
        <div
          class="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between"
        >
          <h2 class="text-sm font-semibold text-gray-900">
            {{ $t("rateCardEditPage.editor.title") }}
          </h2>
          <div class="flex flex-wrap gap-2">
            <Button variant="outline" size="sm" class="bg-white" @click="openSimulation('draft')">
              <Calculator class="h-3.5 w-3.5" />{{ $t("priceSimulation.run") }}
            </Button>
            <Button
              variant="outline"
              size="sm"
              class="bg-white"
              @click="previewOpen = !previewOpen"
            >
              <EyeOff v-if="previewOpen" class="h-3.5 w-3.5" />
              <Eye v-else class="h-3.5 w-3.5" />
              {{
                $t(
                  previewOpen
                    ? "rateCardEditPage.timeline.hidePreview"
                    : "rateCardEditPage.timeline.showPreview",
                )
              }}
            </Button>
            <Button variant="ghost" size="sm" class="text-gray-600" @click="hideEditor">
              {{ $t("rateCardEditPage.timeline.hideEditor") }}
            </Button>
          </div>
        </div>
        <RateCardVersionEditor
          v-model="editor"
          :scene="detail.scene"
          :currency="detail.currency_code"
          :disabled="store.mutationLoading"
        />
        <div
          v-if="issues.length"
          role="alert"
          class="rounded-xl border border-red-200 bg-red-50/80 p-4 text-sm text-red-700"
        >
          <p class="font-semibold">
            {{ $t("rateCardEditPage.editor.validationTitle") }}
          </p>
          <ul class="mt-2 space-y-1 text-xs">
            <li v-for="issue in issues" :key="`${issue.path}:${issue.code}`">
              <span class="font-mono">{{ issue.path }}</span>: {{ issue.code === "schedule_required" ? $t("rateCardSchedule.scheduleRequired") : issue.message }}
            </li>
          </ul>
        </div>
        <div
          v-if="previewOpen && previewPayload"
          class="rounded-xl border border-gray-200/80 bg-white p-4"
        >
          <RateCardVersionPreview
            data-rate-card-preview
            :pricing="previewPayload"
            :schedule-id="editor?.mode === 'SCHEDULED' ? editor.scheduleId : null"
            :currency="detail.currency_code"
          />
        </div>
        <div class="flex justify-end gap-2">
          <Button variant="outline" class="bg-white" :disabled="store.mutationLoading" @click="hideEditor">
            {{ $t("common.cancel") }}
          </Button>
          <Button
            :disabled="store.mutationLoading || !lifecycle?.canCreateVersion"
            @click="saveVersion"
          >
            <Loader2 v-if="store.mutationLoading" class="h-4 w-4 animate-spin" />
            <Save v-else class="h-4 w-4" />{{ $t("rateCardEditPage.actions.createVersion") }}
          </Button>
        </div>
      </section>

      <RateCardTimeline
        :detail="detail"
        :busy="store.mutationLoading"
        @reuse-version="openEditor"
        @cancel-version="cancelVersion"
      />
      <PriceSimulationDialog
        v-model:open="simulationOpen"
        :target="simulationTarget"
        :subtitle="simulationMode === 'current' ? $t('rateCardEditPage.timeline.currentTitle') : undefined"
      />
      <p
        v-if="store.mutationError"
        role="alert"
        class="rounded-xl border border-red-200 bg-red-50/80 p-4 text-sm text-red-700"
      >
        {{ store.mutationError.message }}
      </p>
    </template>
  </CrudPageLayout>
</template>
