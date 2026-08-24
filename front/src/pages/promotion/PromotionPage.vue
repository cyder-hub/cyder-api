<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { FilterX, Loader2, Plus, RefreshCcw } from "lucide-vue-next";

import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useAppI18n } from "@/i18n";
import { getModelSummaryList } from "@/services/models";
import * as promotionService from "@/services/promotions";
import { getProviderSummaryList } from "@/services/providers";
import { confirm, toastController } from "@/services/uiFeedback";
import type {
  ModelSummaryItem,
  PromotionDetail,
  PromotionListQuery,
  PromotionPhase,
  PromotionScope,
  ProviderSummaryItem,
} from "@/services/types";
import EffectivePromotionPanel from "./components/EffectivePromotionPanel.vue";
import PromotionCards from "./components/PromotionCards.vue";
import PromotionFormDrawer from "./components/PromotionFormDrawer.vue";
import PromotionTable from "./components/PromotionTable.vue";
import {
  buildPromotionPayload,
  createPromotionFormDraft,
  formatUtcInput,
  parseUtcInput,
  type PromotionFormDraft,
  type PromotionFormMode,
  validatePromotionForm,
} from "./composables/promotionForm";
import { normalizePromotionError } from "./composables/promotionErrors";
import {
  buildPromotionRouteQuery,
  createPromotionListController,
  createPromotionListState,
  parsePromotionRouteQuery,
  type PromotionRouteQuery,
} from "./composables/promotionListState";
import {
  promotionIntervalLabel,
  promotionTargetLabel,
} from "./composables/promotionPresentation";

const { t } = useAppI18n();
const route = useRoute();
const router = useRouter();
const listState = reactive(createPromotionListState());
const listController = createPromotionListController(
  { list: promotionService.getPromotionList },
  listState,
);

const providers = ref<ProviderSummaryItem[]>([]);
const models = ref<ModelSummaryItem[]>([]);
const catalogError = ref<string | null>(null);
const filterScope = ref<PromotionScope | "ALL">("ALL");
const filterTargetId = ref("");
const filterPhase = ref<PromotionPhase | "ALL">("ALL");
const filterActiveAt = ref("");

const formOpen = ref(false);
const formMode = ref<PromotionFormMode>("create");
const formDraft = ref<PromotionFormDraft>(createPromotionFormDraft());
const formSaving = ref(false);
const formServerError = ref<string | null>(null);
const busyId = ref<number | null>(null);
const editingPromotionId = ref<number | null>(null);
const validationNow = ref(Date.now());

const page = computed(() => listState.filters.page ?? 1);
const pageSize = computed(() => listState.filters.page_size ?? 20);
const pageCount = computed(() =>
  Math.max(1, Math.ceil(listState.total / pageSize.value)),
);
const formErrors = computed(() =>
  validatePromotionForm(formDraft.value, formMode.value, validationNow.value),
);
const filterTargets = computed(() => {
  if (filterScope.value === "PROVIDER") return providers.value;
  if (filterScope.value === "MODEL") return models.value;
  return [];
});

function optionLabel(option: ProviderSummaryItem | ModelSummaryItem): string {
  return "model_name" in option
    ? `${option.model_name} · ${option.provider_name} · #${option.id}`
    : `${option.name} · ${option.provider_key} · #${option.id}`;
}

function hydrateFilters(filters: PromotionListQuery): void {
  filterScope.value = filters.scope ?? "ALL";
  filterTargetId.value = filters.target_id ? String(filters.target_id) : "";
  filterPhase.value = filters.phase ?? "ALL";
  filterActiveAt.value = formatUtcInput(filters.active_at ?? null);
}

async function loadRouteQuery(): Promise<void> {
  const filters = parsePromotionRouteQuery(route.query as PromotionRouteQuery);
  hydrateFilters(filters);
  await listController.load(filters);
}

function replaceFilters(patch: Partial<PromotionListQuery>): void {
  const current = parsePromotionRouteQuery(route.query as PromotionRouteQuery);
  const next = { ...current, ...patch };
  if (!next.scope) delete next.target_id;
  void router.replace({
    name: "Promotion",
    query: buildPromotionRouteQuery(next),
  });
}

function changeFilterScope(value: unknown): void {
  const scope = value as PromotionScope | "ALL";
  filterScope.value = scope;
  filterTargetId.value = "";
  replaceFilters({
    scope: scope === "ALL" ? undefined : scope,
    target_id: undefined,
    page: 1,
  });
}

function changeFilterTarget(value: unknown): void {
  filterTargetId.value = String(value);
  applyFilters();
}

function changeFilterPhase(value: unknown): void {
  filterPhase.value = value as PromotionPhase | "ALL";
  applyFilters();
}

function applyFilters(): void {
  const targetId = /^\d+$/.test(filterTargetId.value)
    ? Number(filterTargetId.value)
    : undefined;
  const activeAt = filterActiveAt.value
    ? parseUtcInput(filterActiveAt.value) ?? undefined
    : undefined;
  replaceFilters({
    scope: filterScope.value === "ALL" ? undefined : filterScope.value,
    target_id:
      filterScope.value !== "ALL" && targetId && Number.isSafeInteger(targetId)
        ? targetId
        : undefined,
    phase: filterPhase.value === "ALL" ? undefined : filterPhase.value,
    active_at:
      activeAt !== undefined && Number.isSafeInteger(activeAt) && activeAt >= 0
        ? activeAt
        : undefined,
    page: 1,
  });
}

function resetFilters(): void {
  void router.replace({
    name: "Promotion",
    query: buildPromotionRouteQuery({ page: 1, page_size: 20 }),
  });
}

function changePage(next: number): void {
  replaceFilters({ page: Math.min(Math.max(1, next), pageCount.value) });
}

function changePageSize(value: unknown): void {
  const next = Number(value);
  replaceFilters({
    page: 1,
    page_size: [20, 50, 100].includes(next) ? next : 20,
  });
}

async function loadTargets(): Promise<void> {
  catalogError.value = null;
  try {
    const [providerItems, modelItems] = await Promise.all([
      getProviderSummaryList(),
      getModelSummaryList(),
    ]);
    providers.value = providerItems;
    models.value = modelItems;
  } catch (error) {
    catalogError.value = normalizePromotionError(
      error,
      t("promotionPage.catalogError"),
    ).message;
  }
}

function openCreate(): void {
  formMode.value = "create";
  editingPromotionId.value = null;
  validationNow.value = Date.now();
  formDraft.value = createPromotionFormDraft();
  if (listState.filters.scope && listState.filters.target_id) {
    formDraft.value.scope = listState.filters.scope;
    formDraft.value.target_id = String(listState.filters.target_id);
  }
  formServerError.value = null;
  formOpen.value = true;
}

function openEdit(promotion: PromotionDetail): void {
  if (!promotion.capabilities.can_update) return;
  formMode.value = "edit";
  editingPromotionId.value = promotion.id;
  validationNow.value = Date.now();
  formDraft.value = createPromotionFormDraft(promotion);
  formServerError.value = null;
  formOpen.value = true;
}

function closeForm(): void {
  if (formSaving.value) return;
  formOpen.value = false;
  editingPromotionId.value = null;
  formServerError.value = null;
}

async function reloadConflict(promotionId: number): Promise<void> {
  const latest = await promotionService.getPromotion(promotionId);
  await listController.load(listState.filters);
  if (latest?.capabilities.can_update) {
    formDraft.value = createPromotionFormDraft(latest);
  } else {
    formOpen.value = false;
  }
}

async function submitForm(): Promise<void> {
  validationNow.value = Date.now();
  if (formSaving.value || Object.keys(formErrors.value).length > 0) return;
  formSaving.value = true;
  formServerError.value = null;
  try {
    if (formMode.value === "create") {
      await promotionService.createPromotion(
        buildPromotionPayload(formDraft.value, "create", Date.now()),
      );
      toastController.success(t("promotionPage.messages.created"));
    } else {
      const promotionId = editingPromotionId.value;
      if (!promotionId) throw new Error(t("promotionPage.validation.STALE_IDENTITY"));
      await promotionService.updatePromotion(
        promotionId,
        buildPromotionPayload(formDraft.value, "edit", Date.now()),
      );
      toastController.success(t("promotionPage.messages.updated"));
    }
    formOpen.value = false;
    await listController.load(listState.filters);
  } catch (error) {
    const normalized = normalizePromotionError(
      error,
      t("promotionPage.messages.saveFailed"),
    );
    formServerError.value = normalized.message;
    if (normalized.revisionConflict && formMode.value === "edit") {
      if (editingPromotionId.value !== null) {
        await reloadConflict(editingPromotionId.value);
      }
      formServerError.value = t("promotionPage.messages.revisionReloaded");
    }
  } finally {
    formSaving.value = false;
  }
}

async function runLifecycle(
  promotion: PromotionDetail,
  action: "cancel" | "terminate",
): Promise<void> {
  const allowed =
    action === "cancel"
      ? promotion.capabilities.can_cancel
      : promotion.capabilities.can_terminate;
  if (!allowed || busyId.value !== null) return;
  const confirmed = await confirm({
    title: t(`promotionPage.confirm.${action}Title`, { name: promotion.name }),
    description: t(`promotionPage.confirm.${action}Description`, {
      target: promotionTargetLabel(promotion),
      interval: promotionIntervalLabel(
        promotion.starts_at,
        promotion.ends_at,
        t("promotionPage.openEnded"),
      ),
    }),
    confirmText: t(`promotionPage.actions.${action}`),
  });
  if (!confirmed) return;

  busyId.value = promotion.id;
  try {
    const payload = { expected_revision: promotion.revision };
    if (action === "cancel") {
      await promotionService.cancelPromotion(promotion.id, payload);
    } else {
      await promotionService.terminatePromotion(promotion.id, payload);
    }
    toastController.success(
      t(
        action === "cancel"
          ? "promotionPage.messages.cancelled"
          : "promotionPage.messages.terminated",
      ),
    );
    await listController.load(listState.filters);
  } catch (error) {
    const normalized = normalizePromotionError(error);
    if (normalized.revisionConflict || normalized.timelineConflict) {
      await listController.load(listState.filters);
    }
    toastController.error(t("promotionPage.messages.actionFailed"), normalized.message);
  } finally {
    busyId.value = null;
  }
}

function openTarget(promotion: PromotionDetail): void {
  if (!promotion.target_summary.target_exists) return;
  if (promotion.target.scope === "PROVIDER") {
    void router.push({
      name: "ProviderEdit",
      params: { id: promotion.target.provider_id },
    });
  } else {
    void router.push({ name: "ModelEdit", params: { id: promotion.target.model_id } });
  }
}

watch(
  () => route.query,
  () => void loadRouteQuery(),
  { deep: true, immediate: true },
);

onMounted(() => void loadTargets());
onBeforeUnmount(listController.stop);
</script>

<template>
  <CrudPageLayout
    :title="t('promotionPage.title')"
    :help="t('promotionPage.subtitle')"
    :help-label="t('promotionPage.helpLabel')"
    content-class="space-y-4"
  >
    <template #actions>
      <Button variant="outline" class="w-full sm:w-auto" :disabled="listState.loading" @click="loadRouteQuery">
        <RefreshCcw class="h-4 w-4" />
        {{ t("common.refresh") }}
      </Button>
      <Button class="w-full sm:w-auto" :disabled="Boolean(catalogError)" @click="openCreate">
        <Plus class="h-4 w-4" />
        {{ t("promotionPage.actions.create") }}
      </Button>
    </template>

    <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
      <div class="grid grid-cols-1 gap-4 sm:grid-cols-2 xl:grid-cols-5">
        <div>
          <Label for="promotion-filter-scope">{{ t("promotionPage.filters.scope") }}</Label>
          <Select :model-value="filterScope" @update:model-value="changeFilterScope">
            <SelectTrigger id="promotion-filter-scope" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="ALL">{{ t("promotionPage.filters.allScopes") }}</SelectItem>
              <SelectItem value="PROVIDER">{{ t("promotion.scope.PROVIDER") }}</SelectItem>
              <SelectItem value="MODEL">{{ t("promotion.scope.MODEL") }}</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div>
          <Label for="promotion-filter-target">{{ t("promotionPage.filters.target") }}</Label>
          <Select :model-value="filterTargetId" :disabled="filterScope === 'ALL'" @update:model-value="changeFilterTarget">
            <SelectTrigger id="promotion-filter-target" class="mt-1.5 w-full">
              <SelectValue :placeholder="t('promotionPage.filters.allTargets')" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="ALL">{{ t("promotionPage.filters.allTargets") }}</SelectItem>
              <SelectItem v-for="target in filterTargets" :key="target.id" :value="String(target.id)">
                {{ optionLabel(target) }}
              </SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div>
          <Label for="promotion-filter-phase">{{ t("promotionPage.filters.phase") }}</Label>
          <Select :model-value="filterPhase" @update:model-value="changeFilterPhase">
            <SelectTrigger id="promotion-filter-phase" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="ALL">{{ t("promotionPage.filters.allPhases") }}</SelectItem>
              <SelectItem value="FUTURE">{{ t("promotion.phase.FUTURE") }}</SelectItem>
              <SelectItem value="CURRENT">{{ t("promotion.phase.CURRENT") }}</SelectItem>
              <SelectItem value="HISTORICAL">{{ t("promotion.phase.HISTORICAL") }}</SelectItem>
              <SelectItem value="CANCELLED">{{ t("promotion.phase.CANCELLED") }}</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div>
          <Label for="promotion-filter-active-at">{{ t("promotionPage.filters.activeAt") }}</Label>
          <Input id="promotion-filter-active-at" v-model="filterActiveAt" type="datetime-local" step="1" class="mt-1.5" @change="applyFilters" />
        </div>
        <div class="grid grid-cols-2 gap-2 sm:col-span-2 xl:col-span-1 xl:flex xl:items-end">
          <div class="xl:flex-1">
            <Label for="promotion-page-size">{{ t("promotionPage.filters.pageSize") }}</Label>
            <Select :model-value="String(pageSize)" @update:model-value="changePageSize">
              <SelectTrigger id="promotion-page-size" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="20">20</SelectItem>
                <SelectItem value="50">50</SelectItem>
                <SelectItem value="100">100</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <Button variant="outline" class="mt-6 w-full xl:w-auto" @click="resetFilters">
            <FilterX class="h-4 w-4" />
            <span class="xl:sr-only">{{ t("promotionPage.filters.reset") }}</span>
          </Button>
        </div>
      </div>
      <p class="mt-3 text-xs leading-5 text-gray-500">{{ t("promotionPage.filters.utcHint") }}</p>
    </section>

    <div v-if="catalogError" role="alert" class="rounded-xl border border-amber-200 bg-amber-50 px-4 py-3 text-sm text-amber-800">
      {{ catalogError }}
      <Button variant="ghost" size="sm" class="ml-2" @click="loadTargets">{{ t("common.retry") }}</Button>
    </div>

    <EffectivePromotionPanel :providers="providers" :models="models" />

    <div v-if="listState.loading" class="flex items-center justify-center rounded-xl border border-gray-200 bg-white py-16 text-sm text-gray-500">
      <Loader2 class="mr-2 h-5 w-5 animate-spin" />
      {{ t("promotionPage.loading") }}
    </div>
    <div v-else-if="listState.error" role="alert" class="rounded-xl border border-red-200 bg-red-50 px-4 py-5 text-sm text-red-700">
      <p>{{ listState.error }}</p>
      <Button variant="outline" size="sm" class="mt-3" @click="loadRouteQuery">{{ t("common.retry") }}</Button>
    </div>
    <div v-else-if="listState.items.length === 0" class="rounded-xl border border-dashed border-gray-300 bg-white px-4 py-14 text-center">
      <p class="text-sm font-medium text-gray-800">{{ t("promotionPage.empty") }}</p>
      <p class="mt-1 text-xs text-gray-500">{{ t("promotionPage.emptyHint") }}</p>
    </div>
    <template v-else>
      <PromotionCards
        :promotions="listState.items"
        :busy-id="busyId"
        @edit="openEdit"
        @cancel="runLifecycle($event, 'cancel')"
        @terminate="runLifecycle($event, 'terminate')"
        @open-target="openTarget"
      />
      <PromotionTable
        :promotions="listState.items"
        :busy-id="busyId"
        @edit="openEdit"
        @cancel="runLifecycle($event, 'cancel')"
        @terminate="runLifecycle($event, 'terminate')"
        @open-target="openTarget"
      />

      <footer class="flex flex-col gap-3 rounded-xl border border-gray-200 bg-white px-4 py-3 sm:flex-row sm:items-center sm:justify-between">
        <p class="text-sm text-gray-500">
          {{ t("promotionPage.pagination.summary", { total: listState.total, page, pages: pageCount }) }}
        </p>
        <div class="grid grid-cols-2 gap-2 sm:flex">
          <Button variant="outline" :disabled="page <= 1 || listState.loading" @click="changePage(page - 1)">
            {{ t("promotionPage.pagination.previous") }}
          </Button>
          <Button variant="outline" :disabled="page >= pageCount || listState.loading" @click="changePage(page + 1)">
            {{ t("promotionPage.pagination.next") }}
          </Button>
        </div>
      </footer>
    </template>

    <template #modals>
      <PromotionFormDrawer
        v-model:draft="formDraft"
        :open="formOpen"
        :mode="formMode"
        :saving="formSaving"
        :server-error="formServerError"
        :errors="formErrors"
        :providers="providers"
        :models="models"
        @close="closeForm"
        @submit="submitForm"
      />
    </template>
  </CrudPageLayout>
</template>
