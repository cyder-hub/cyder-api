<script setup lang="ts">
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
  buildPricingV5Payload,
  buildPricingV5Structure,
  createEmptyPricingV5Editor,
  hydratePricingV5Editor,
} from "./composables/pricingProfileV5Editor";
import { buildRateCardRouteQuery, parseRateCardRouteQuery } from "./composables/rateCardListState";

const route = useRoute();
const router = useRouter();
const { t } = useI18n();
const store = useRateCardStore();
const editor = ref<ReturnType<typeof createEmptyPricingV5Editor> | null>(null);
const baseline = ref("");
const editorOpen = ref(false);
const previewOpen = ref(false);
const simulationOpen = ref(false);
const simulationTarget = computed<PriceSimulationTarget | null>(() => {
  if (!editor.value || !detail.value) return null;
  const structure = buildPricingV5Structure(editor.value, detail.value.scene);
  return { kind: "DRAFT", scene: detail.value.scene, currency: detail.value.currency_code, scheduleId: editor.value?.mode === "SCHEDULED" ? editor.value.scheduleId : null, pricing: structure.ok ? structure.pricing : null };
});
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
  const result = buildPricingV5Payload(editor.value, detail.value.scene);
  return result.ok ? result.pricing : null;
});

function resetEditor(): void {
  if (!detail.value) return;
  editor.value = createEmptyPricingV5Editor(detail.value.scene);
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
    ? hydratePricingV5Editor(version)
    : createEmptyPricingV5Editor(detail.value.scene);
  baseline.value = buildRateCardEditorSnapshot(editor.value);
  issues.value = [];
  editorOpen.value = true;
}
async function saveVersion(): Promise<void> {
  if (!detail.value || !editor.value || !lifecycle.value?.canCreateVersion)
    return;
  const built = buildPricingV5Payload(editor.value, detail.value.scene);
  if (!built.ok) {
    issues.value = built.issues;
    return;
  }
  try {
    const updated = await store.runDetailMutation(() =>
      createRateCardVersion(detail.value!.id, {
        pricing_schema_version: 5,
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
    :loading="store.detailLoading"
    :error="store.detailError?.message"
    :empty="!detail"
    content-class="space-y-5"
  >
    <template #actions
      ><Button
        v-if="lifecycle?.canCreateVersion"
        variant="outline"
        @click="openEditor()"
        ><Plus />{{ $t("rateCardEditPage.actions.createVersion") }}</Button
      ><Button variant="outline" @click="back"
        ><ArrowLeft />{{ $t("common.back") }}</Button
      ></template
    >
    <template #loading
      ><div class="flex justify-center py-20">
        <Loader2 class="animate-spin" /></div
    ></template>
    <template v-if="detail">
      <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
        <div
          class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between"
        >
          <div>
            <div class="flex flex-wrap items-center gap-2">
              <Badge variant="outline">{{
                $t(`modelCapabilities.items.${detail.scene}.label`)
              }}</Badge
              ><Badge variant="outline">{{ detail.currency_code }}</Badge
              ><Badge v-if="detail.archived_at" variant="outline">{{
                $t("rateCardPage.status.archived")
              }}</Badge>
            </div>
            <p class="mt-3 text-sm text-gray-600">
              {{ detail.description || $t("rateCardEditPage.noDescription") }}
            </p>
            <p class="mt-2 text-xs text-gray-500">
              {{ $t("rateCardV2.immutableIdentity") }}
            </p>
          </div>
          <span class="font-mono text-xs text-gray-500"
            >rev {{ detail.revision }}</span
          >
        </div>
      </section>

      <section
        data-rate-card-current
        class="space-y-4 rounded-xl border border-gray-200 bg-white p-4 sm:p-5"
      >
        <div
          class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between"
        >
          <div>
            <h2 class="text-base font-semibold text-gray-900">
              {{ $t("rateCardEditPage.timeline.currentTitle") }}
            </h2>
            <p class="mt-1 text-sm text-gray-500">
              {{ $t("rateCardEditPage.timeline.currentHint") }}
            </p>
          </div>
          <Button
            v-if="lifecycle?.currentVersion && lifecycle.canCreateVersion"
            variant="outline"
            size="sm"
            @click="openEditor(lifecycle.currentVersion.id)"
            >{{ $t("rateCardEditPage.timeline.reuse") }}</Button
          >
        </div>
        <RateCardVersionPreview
          v-if="lifecycle?.currentVersion"
          :version="lifecycle.currentVersion"
          :currency="detail.currency_code"
        />
        <p
          v-else
          class="rounded-lg border border-dashed border-gray-200 py-8 text-center text-sm text-gray-500"
        >
          {{ $t("rateCardEditPage.timeline.noCurrent") }}
        </p>
      </section>

      <section v-if="editorOpen && editor" class="space-y-4">
        <div
          class="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between"
        >
          <h2 class="text-base font-semibold">
            {{ $t("rateCardEditPage.editor.title") }}
          </h2>
          <div class="flex gap-2">
            <Button variant="outline" size="sm" @click="simulationOpen = true"><Calculator />{{ $t("priceSimulation.run") }}</Button>
            <Button
              variant="outline"
              size="sm"
              @click="previewOpen = !previewOpen"
              ><EyeOff v-if="previewOpen" /><Eye v-else />{{
                $t(
                  previewOpen
                    ? "rateCardEditPage.timeline.hidePreview"
                    : "rateCardEditPage.timeline.showPreview",
                )
              }}</Button
            ><Button variant="ghost" size="sm" @click="hideEditor">{{
              $t("rateCardEditPage.timeline.hideEditor")
            }}</Button>
          </div>
        </div>
        <RateCardVersionEditor
          v-model="editor"
          :scene="detail.scene"
          :currency="detail.currency_code"
          :disabled="store.mutationLoading || detail.archived_at !== null"
        />
        <div
          v-if="issues.length"
          role="alert"
          class="rounded-lg border border-red-200 bg-red-50 p-4 text-sm text-red-700"
        >
          <p class="font-semibold">
            {{ $t("rateCardEditPage.editor.validationTitle") }}
          </p>
          <ul class="mt-2 space-y-1">
            <li v-for="issue in issues" :key="`${issue.path}:${issue.code}`">
              <span class="font-mono">{{ issue.path }}</span
              >: {{ issue.code === "schedule_required" ? $t("rateCardV3.scheduleRequired") : issue.message }}
            </li>
          </ul>
        </div>
        <RateCardVersionPreview
          v-if="previewOpen && previewPayload"
          data-rate-card-preview
          :pricing="previewPayload"
          :schedule-id="editor?.mode === 'SCHEDULED' ? editor.scheduleId : null"
          :currency="detail.currency_code"
        />
        <div class="flex justify-end">
          <Button
            :disabled="store.mutationLoading || !lifecycle?.canCreateVersion"
            @click="saveVersion"
            ><Loader2 v-if="store.mutationLoading" class="animate-spin" /><Save
              v-else
            />{{ $t("rateCardEditPage.actions.createVersion") }}</Button
          >
        </div>
      </section>

      <RateCardTimeline
        :detail="detail"
        :busy="store.mutationLoading"
        @reuse-version="openEditor"
        @cancel-version="cancelVersion"
      />
      <PriceSimulationDialog v-model:open="simulationOpen" :target="simulationTarget" />
      <p
        v-if="store.mutationError"
        role="alert"
        class="rounded-lg border border-red-200 bg-red-50 p-4 text-sm text-red-700"
      >
        {{ store.mutationError.message }}
      </p>
    </template>
  </CrudPageLayout>
</template>
