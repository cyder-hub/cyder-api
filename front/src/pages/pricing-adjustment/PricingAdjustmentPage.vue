<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { computed, onBeforeUnmount, onMounted, reactive, ref } from "vue";
import { useMediaQuery } from "@vueuse/core";
import { useRoute } from "vue-router";
import { Loader2, Plus, SlidersHorizontal, Square, Trash2, X } from "lucide-vue-next";

import CrudPageLayout from "@/components/CrudPageLayout.vue";
import PricingTabs from "@/components/pricing/PricingTabs.vue";
import ProviderModelFilter from "@/components/ProviderModelFilter.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Drawer,
  DrawerContent,
  DrawerDescription,
  DrawerFooter,
  DrawerHeader,
  DrawerTitle,
} from "@/components/ui/drawer";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Skeleton } from "@/components/ui/skeleton";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useModelStore } from "@/store/modelStore";
import {
  createPricingAdjustment,
  deletePricingAdjustment,
  getPricingAdjustmentList,
  stopPricingAdjustment,
} from "@/services/pricingAdjustments";
import type {
  ModelSummaryItem,
  PricingAdjustmentDetail,
  PricingAdjustmentPhase,
} from "@/services/types";
import { confirm, toastController } from "@/services/uiFeedback";
import { formatTimestamp } from "@/utils/datetime";
import {
  formatFactorPermille,
  parseFactorPermille,
} from "@/pages/rate-card/composables/rateCardNumbers";
import { useI18n } from "vue-i18n";

const { t } = useI18n();
const modelStore = useModelStore();
const route = useRoute();
const isDesktop = useMediaQuery("(min-width: 768px)");
const items = ref<PricingAdjustmentDetail[]>([]);
const models = ref<ModelSummaryItem[]>([]);
const total = ref(0);
const page = ref(1);
const pageSize = ref(20);
const modelFilter = ref("ALL");
const phaseFilter = ref<PricingAdjustmentPhase | "ALL">("ALL");
const loading = ref(false);
const hasLoadedOnce = ref(false);
const error = ref<string | null>(null);
const busyId = ref<number | null>(null);
const isInitialLoading = computed(
  () => loading.value && !hasLoadedOnce.value && !items.value.length,
);
const phaseBadgeClass = (phase: PricingAdjustmentPhase) => {
  switch (phase) {
    case "ACTIVE":
      return "border-emerald-200 bg-emerald-50 text-emerald-700";
    case "SCHEDULED":
      return "border-amber-200 bg-amber-50 text-amber-800";
    case "STOPPED":
      return "border-gray-200 bg-gray-100 text-gray-600";
    case "EXPIRED":
      return "border-gray-200 bg-gray-100 text-gray-500";
  }
};
const phaseDotClass = (phase: PricingAdjustmentPhase) => {
  switch (phase) {
    case "ACTIVE":
      return "bg-emerald-500";
    case "SCHEDULED":
      return "bg-amber-500";
    default:
      return "bg-gray-400";
  }
};
const formOpen = ref(false);
const formSaving = ref(false);
const formError = ref<string | null>(null);
const controller = ref<AbortController | null>(null);
const form = reactive({
  modelId: "",
  name: "",
  description: "",
  factor: "1",
  startsAt: "",
  endsAt: "",
});
const browserTimezone =
  Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
const routeModelId = computed(() =>
  typeof route.query.model_id === "string" && /^\d+$/.test(route.query.model_id)
    ? route.query.model_id
    : "",
);
const lockedModel = computed(() =>
  routeModelId.value
    ? (models.value.find((model) => String(model.id) === routeModelId.value) ??
      null)
    : null,
);
const providerOptions = computed(() => [
  ...new Map(
    models.value.map((model) => [
      model.provider_id,
      { value: String(model.provider_id), label: model.provider_name },
    ]),
  ).values(),
]);
const modelOptions = computed(() =>
  models.value.map((model) => ({
    value: String(model.id),
    label: model.public_name,
    providerId: String(model.provider_id),
  })),
);
const localInput = (timestamp: number) => {
  const date = new Date(
    timestamp - new Date(timestamp).getTimezoneOffset() * 60_000,
  );
  return date.toISOString().slice(0, 16);
};
const localPreview = computed(() => {
  const starts = Date.parse(form.startsAt);
  const ends = Date.parse(form.endsAt);
  return {
    local:
      Number.isFinite(starts) && Number.isFinite(ends)
        ? `${new Date(starts).toLocaleString()} → ${new Date(ends).toLocaleString()}`
        : "",
    utc:
      Number.isFinite(starts) && Number.isFinite(ends)
        ? `${new Date(starts).toISOString()} → ${new Date(ends).toISOString()}`
        : "",
  };
});

const pageCount = computed(() =>
  Math.max(1, Math.ceil(total.value / pageSize.value)),
);
const phaseLabel = (phase: PricingAdjustmentPhase) =>
  t(`pricingAdjustmentPage.phases.${phase}`);
const modelName = (modelId: number) =>
  models.value.find((model) => model.id === modelId)?.public_name ??
  t("common.notAvailable");
const canStop = (item: PricingAdjustmentDetail) => item.phase === "ACTIVE";
const canDelete = (item: PricingAdjustmentDetail) => item.phase === "SCHEDULED";

function resetForm(): void {
  const start = Date.now() + 5 * 60_000;
  form.modelId =
    routeModelId.value ||
    (modelFilter.value === "ALL" ? "" : modelFilter.value);
  form.name = "";
  form.description = "";
  form.factor = "1";
  form.startsAt = localInput(start);
  form.endsAt = localInput(start + 24 * 60 * 60_000);
  formError.value = null;
}

async function load(): Promise<void> {
  controller.value?.abort();
  const nextController = new AbortController();
  controller.value = nextController;
  loading.value = true;
  error.value = null;
  try {
    const result = await getPricingAdjustmentList(
      {
        model_id:
          modelFilter.value === "ALL" ? undefined : Number(modelFilter.value),
        phase: phaseFilter.value === "ALL" ? undefined : phaseFilter.value,
        page: page.value,
        page_size: pageSize.value,
      },
      nextController.signal,
    );
    if (controller.value !== nextController) return;
    items.value = result.items;
    total.value = result.total;
    page.value = result.page;
    pageSize.value = result.page_size;
    hasLoadedOnce.value = true;
  } catch (cause) {
    if (nextController.signal.aborted) return;
    error.value = cause instanceof Error ? cause.message : String(cause);
  } finally {
    if (controller.value === nextController) {
      loading.value = false;
      hasLoadedOnce.value = true;
    }
  }
}

async function loadModels(): Promise<void> {
  try {
    await modelStore.fetchModels();
    models.value = modelStore.models;
  } catch (cause) {
    error.value = cause instanceof Error ? cause.message : String(cause);
  }
}

function openCreate(): void {
  resetForm();
  formOpen.value = true;
}

async function submit(): Promise<void> {
  if (formSaving.value) return;
  formError.value = null;
  const modelId = Number(form.modelId);
  const startsAt = Date.parse(form.startsAt);
  const endsAt = Date.parse(form.endsAt);
  try {
    if (!Number.isSafeInteger(modelId) || modelId <= 0)
      throw new Error(t("pricingAdjustmentPage.validation.model"));
    if (!form.name.trim())
      throw new Error(t("pricingAdjustmentPage.validation.name"));
    if (!Number.isSafeInteger(startsAt) || startsAt < Date.now())
      throw new Error(t("pricingAdjustmentPage.validation.startsAt"));
    if (!Number.isSafeInteger(endsAt) || endsAt <= startsAt)
      throw new Error(t("pricingAdjustmentPage.validation.endsAt"));
    const factor = parseFactorPermille(form.factor);
    formSaving.value = true;
    await createPricingAdjustment({
      model_id: modelId,
      name: form.name.trim(),
      description: form.description.trim() || null,
      factor_permille: factor,
      starts_at: startsAt,
      ends_at: endsAt,
    });
    formOpen.value = false;
    toastController.success(t("pricingAdjustmentPage.messages.created"));
    await load();
  } catch (cause) {
    formError.value = cause instanceof Error ? cause.message : String(cause);
  } finally {
    formSaving.value = false;
  }
}

async function stop(item: PricingAdjustmentDetail): Promise<void> {
  if (!canStop(item) || busyId.value !== null) return;
  if (
    !(await confirm(
      t("pricingAdjustmentPage.confirm.stop", { name: item.name }),
    ))
  )
    return;
  busyId.value = item.id;
  try {
    await stopPricingAdjustment(item.id);
    toastController.success(t("pricingAdjustmentPage.messages.stopped"));
    await load();
  } catch (cause) {
    toastController.error(
      cause instanceof Error ? cause.message : String(cause),
    );
  } finally {
    busyId.value = null;
  }
}

async function remove(item: PricingAdjustmentDetail): Promise<void> {
  if (!canDelete(item) || busyId.value !== null) return;
  if (
    !(await confirm(
      t("pricingAdjustmentPage.confirm.delete", { name: item.name }),
    ))
  )
    return;
  busyId.value = item.id;
  try {
    await deletePricingAdjustment(item.id);
    toastController.success(t("pricingAdjustmentPage.messages.deleted"));
    await load();
  } catch (cause) {
    toastController.error(
      cause instanceof Error ? cause.message : String(cause),
    );
  } finally {
    busyId.value = null;
  }
}

function applyFilters(): void {
  page.value = 1;
  void load();
}

onMounted(async () => {
  await loadModels();
  if (routeModelId.value) modelFilter.value = routeModelId.value;
  await load();
  if (route.query.create === "1") openCreate();
});
onBeforeUnmount(() => controller.value?.abort());
</script>

<template>
  <CrudPageLayout
    :title="$t('pricingAdjustmentPage.title')"
    :loading="isInitialLoading"
    :error="error"
    :empty="!isInitialLoading && !loading && !items.length"
    state-mode="inline"
    page-class="app-page--fill"
    shell-class="app-page-shell--fill"
    content-class="app-section--fill"
  >
    <template #navigation>
      <PricingTabs model-value="adjustments">
        <template #actions>
          <Button class="w-full sm:w-auto" @click="openCreate">
            <Plus class="h-4 w-4" />{{ $t("pricingAdjustmentPage.actions.create") }}
          </Button>
        </template>
      </PricingTabs>
    </template>
    <template #loading>
      <div class="overflow-hidden rounded-xl border border-gray-200/80 bg-white">
        <div class="grid grid-cols-6 gap-4 border-b border-gray-200/80 bg-gray-50/80 px-4 py-3">
          <Skeleton v-for="i in 6" :key="i" class="h-3.5 w-20" />
        </div>
        <div class="divide-y divide-gray-100">
          <div v-for="i in 5" :key="i" class="grid grid-cols-6 items-center gap-4 px-4 py-3.5">
            <Skeleton class="h-4 w-32" />
            <Skeleton class="h-3.5 w-28" />
            <Skeleton class="h-4 w-14" />
            <Skeleton class="h-3.5 w-32" />
            <Skeleton class="h-5 w-20 rounded-full" />
            <Skeleton class="ml-auto h-7 w-16" />
          </div>
        </div>
      </div>
    </template>
    <template #error="{ error: pageError }">
      <div class="rounded-xl border border-red-200 bg-red-50 p-4 text-sm text-red-700">
        {{ pageError }}
      </div>
    </template>
    <template #empty>
      <div class="flex flex-col items-center justify-center rounded-xl border border-dashed border-gray-200 bg-white py-20 text-center text-sm text-gray-500">
        <SlidersHorizontal class="mb-3 h-9 w-9 stroke-1 text-gray-400" />
        <p class="font-medium text-gray-700">{{ $t("pricingAdjustmentPage.empty") }}</p>
      </div>
    </template>

    <section class="rounded-xl border border-gray-200/80 bg-white p-3">
      <div class="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
        <div>
          <Label for="adjustment-model-filter" class="mb-1 block text-xs font-medium text-gray-500">{{
            $t("pricingAdjustmentPage.filters.model")
          }}</Label>
          <Select v-model="modelFilter" @update:model-value="applyFilters">
            <SelectTrigger id="adjustment-model-filter" class="h-9 w-full bg-gray-50/50 text-sm">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="ALL">{{ $t("common.all") }}</SelectItem>
              <SelectItem
                v-for="model in models"
                :key="model.id"
                :value="String(model.id)"
              >
                {{ model.public_name }} · {{ model.provider_name }}
              </SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div>
          <Label for="adjustment-phase-filter" class="mb-1 block text-xs font-medium text-gray-500">{{
            $t("pricingAdjustmentPage.filters.phase")
          }}</Label>
          <Select v-model="phaseFilter" @update:model-value="applyFilters">
            <SelectTrigger id="adjustment-phase-filter" class="h-9 w-full bg-gray-50/50 text-sm">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="ALL">{{ $t("common.all") }}</SelectItem>
              <SelectItem value="SCHEDULED">{{ phaseLabel("SCHEDULED") }}</SelectItem>
              <SelectItem value="ACTIVE">{{ phaseLabel("ACTIVE") }}</SelectItem>
              <SelectItem value="EXPIRED">{{ phaseLabel("EXPIRED") }}</SelectItem>
              <SelectItem value="STOPPED">{{ phaseLabel("STOPPED") }}</SelectItem>
            </SelectContent>
          </Select>
        </div>
      </div>
    </section>

    <template v-if="!isInitialLoading && !error && items.length">
      <div class="grid grid-cols-1 gap-3 md:hidden" :class="{ 'opacity-60 transition-opacity': loading }">
        <article
          v-for="item in items"
          :key="item.id"
          class="rounded-xl border border-gray-200/80 bg-white p-4"
        >
          <div class="flex items-start justify-between gap-3">
            <div class="min-w-0">
              <h2 class="truncate text-sm font-semibold text-gray-900">
                {{ item.name }}
              </h2>
              <p class="mt-0.5 truncate font-mono text-xs text-gray-500">
                {{ modelName(item.model_id) }}
              </p>
            </div>
            <Badge :class="['shrink-0 gap-1.5 font-medium', phaseBadgeClass(item.phase)]">
              <span class="h-1.5 w-1.5 shrink-0 rounded-full" :class="phaseDotClass(item.phase)" />
              {{ phaseLabel(item.phase) }}
            </Badge>
          </div>
          <dl class="mt-3 grid grid-cols-2 gap-3 text-xs">
            <div>
              <dt class="text-gray-500">{{ $t("pricingAdjustmentPage.table.factor") }}</dt>
              <dd class="mt-0.5 font-mono font-semibold text-gray-900">
                ×{{ formatFactorPermille(item.factor_permille) }}
              </dd>
            </div>
            <div>
              <dt class="text-gray-500">
                {{ $t("pricingAdjustmentPage.table.interval", { timezone: browserTimezone }) }}
              </dt>
              <dd class="mt-0.5 font-mono text-[11px] text-gray-700">
                {{ formatTimestamp(item.starts_at) }}<br />{{
                  formatTimestamp(item.stopped_at ?? item.ends_at)
                }}
              </dd>
            </div>
          </dl>
          <div v-if="canStop(item) || canDelete(item)" class="mt-3 flex justify-end gap-2 border-t border-gray-100 pt-3">
            <Button
              v-if="canStop(item)"
              size="sm"
              variant="outline"
              :disabled="busyId === item.id"
              @click="stop(item)"
            >
              <Square class="h-3.5 w-3.5" />{{ $t("pricingAdjustmentPage.actions.stop") }}
            </Button>
            <Button
              v-if="canDelete(item)"
              size="sm"
              variant="ghost"
              class="text-red-600 hover:text-red-700"
              :disabled="busyId === item.id"
              @click="remove(item)"
            >
              <Trash2 class="h-3.5 w-3.5" />{{ $t("common.delete") }}
            </Button>
          </div>
        </article>
      </div>

      <div
        class="app-table-region hidden overflow-hidden rounded-xl border border-gray-200/80 bg-white md:block"
        :class="{ 'opacity-60 transition-opacity': loading }"
      >
        <Table scroll>
          <TableHeader sticky>
            <TableRow class="border-b border-gray-200/80 bg-gray-50/80 hover:bg-gray-50/80">
              <TableHead class="text-xs font-medium text-gray-500">{{ $t("pricingAdjustmentPage.table.identity") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ $t("pricingAdjustmentPage.filters.model") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ $t("pricingAdjustmentPage.table.factor") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ $t("pricingAdjustmentPage.table.interval", { timezone: browserTimezone }) }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ $t("pricingAdjustmentPage.filters.phase") }}</TableHead>
              <TableHead class="text-right text-xs font-medium text-gray-500">{{ $t("common.actions") }}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow
              v-for="item in items"
              :key="item.id"
              class="border-b border-gray-100 transition-colors hover:bg-gray-50/70"
            >
              <TableCell class="font-medium text-gray-900">{{ item.name }}</TableCell>
              <TableCell class="font-mono text-xs text-gray-700">{{ modelName(item.model_id) }}</TableCell>
              <TableCell class="font-mono text-xs font-semibold text-gray-900">
                ×{{ formatFactorPermille(item.factor_permille) }}
              </TableCell>
              <TableCell class="whitespace-nowrap font-mono text-xs text-gray-600">
                {{ formatTimestamp(item.starts_at) }}<br />{{
                  formatTimestamp(item.stopped_at ?? item.ends_at)
                }}
              </TableCell>
              <TableCell>
                <Badge :class="['gap-1.5 font-medium', phaseBadgeClass(item.phase)]">
                  <span class="h-1.5 w-1.5 shrink-0 rounded-full" :class="phaseDotClass(item.phase)" />
                  {{ phaseLabel(item.phase) }}
                </Badge>
              </TableCell>
              <TableCell>
                <div class="flex justify-end gap-1">
                  <Button
                    v-if="canStop(item)"
                    size="sm"
                    variant="ghost"
                    class="h-8 px-2.5 text-xs text-gray-700 hover:text-gray-950"
                    :disabled="busyId === item.id"
                    @click="stop(item)"
                  >
                    <Square class="h-3.5 w-3.5" />{{ $t("pricingAdjustmentPage.actions.stop") }}
                  </Button>
                  <Button
                    v-if="canDelete(item)"
                    size="sm"
                    variant="ghost"
                    class="h-8 px-2.5 text-xs text-red-600 hover:text-red-700"
                    :disabled="busyId === item.id"
                    @click="remove(item)"
                  >
                    {{ $t("common.delete") }}
                  </Button>
                </div>
              </TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>

      <div
        v-if="pageCount > 1"
        data-table-pagination
        class="flex shrink-0 items-center justify-between text-xs text-gray-500"
      >
        <span class="tabular-nums">{{ page }} / {{ pageCount }}</span>
        <div class="flex gap-2">
          <Button
            variant="outline"
            size="sm"
            :disabled="page <= 1"
            @click="
              page -= 1;
              load();
            "
          >{{ $t("common.previous") }}</Button>
          <Button
            variant="outline"
            size="sm"
            :disabled="page >= pageCount"
            @click="
              page += 1;
              load();
            "
          >{{ $t("common.next") }}</Button>
        </div>
      </div>
    </template>
  </CrudPageLayout>

  <Drawer
    :open="formOpen"
    :direction="isDesktop ? 'right' : 'bottom'"
    :handle-only="true"
    @update:open="formOpen = $event"
  >
    <DrawerContent
      data-vaul-no-drag
      class="select-text! flex max-h-[92dvh] flex-col p-0 outline-none md:ml-auto md:h-full md:max-h-none md:w-[30rem] md:rounded-none"
    >
      <DrawerHeader class="flex flex-row items-start justify-between gap-3 border-b border-gray-200/80 px-4 py-4 text-left sm:px-6">
        <div class="min-w-0">
          <DrawerTitle class="text-base font-semibold text-gray-900">{{ $t("pricingAdjustmentPage.form.title") }}</DrawerTitle>
          <DrawerDescription class="mt-0.5 text-xs leading-5 text-gray-500">{{
            $t("pricingAdjustmentPage.form.description")
          }}</DrawerDescription>
        </div>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          class="h-8 w-8 shrink-0 text-gray-500 hover:text-gray-900"
          :aria-label="$t('common.close')"
          @click="formOpen = false"
        >
          <X class="h-4 w-4" />
        </Button>
      </DrawerHeader>
      <form class="flex min-h-0 flex-1 flex-col" @submit.prevent="submit">
        <div class="min-h-0 flex-1 space-y-4 overflow-y-auto px-4 py-5 sm:px-6">
          <div v-if="lockedModel">
            <Label>{{ $t("pricingAdjustmentPage.filters.model") }}</Label>
            <Input
              class="mt-1.5"
              :model-value="`${lockedModel.provider_name} · ${lockedModel.public_name}`"
              disabled
            />
          </div>
          <ProviderModelFilter
            v-else
            :provider-id="''"
            :model-id="form.modelId"
            :providers="providerOptions"
            :models="modelOptions"
            @select="form.modelId = $event.model_id"
          />
          <div>
            <Label for="adjustment-name">{{ $t("pricingAdjustmentPage.form.name") }}</Label>
            <Input
              id="adjustment-name"
              v-model="form.name"
              class="mt-1.5"
              maxlength="120"
            />
          </div>
          <div>
            <Label for="adjustment-description">{{ $t("pricingAdjustmentPage.form.note") }}</Label>
            <Input
              id="adjustment-description"
              v-model="form.description"
              class="mt-1.5"
              maxlength="1000"
            />
          </div>
          <div>
            <div class="flex items-center gap-1.5">
              <Label for="adjustment-factor">{{ $t("pricingAdjustmentPage.form.factor") }}</Label>
              <HelpHint :label="$t('common.details')" :content="$t('pricingAdjustmentPage.form.factorHint')" />
            </div>
            <Input
              id="adjustment-factor"
              v-model="form.factor"
              class="mt-1.5 font-mono"
              inputmode="decimal"
            />
          </div>
          <div class="grid gap-3 sm:grid-cols-2">
            <div>
              <Label for="adjustment-start">{{ $t("pricingAdjustmentPage.form.startsAt") }}</Label>
              <Input
                id="adjustment-start"
                v-model="form.startsAt"
                type="datetime-local"
                step="60"
                class="mt-1.5 font-mono text-sm"
              />
            </div>
            <div>
              <Label for="adjustment-end">{{ $t("pricingAdjustmentPage.form.endsAt") }}</Label>
              <Input
                id="adjustment-end"
                v-model="form.endsAt"
                type="datetime-local"
                step="60"
                class="mt-1.5 font-mono text-sm"
              />
            </div>
          </div>
          <dl
            v-if="localPreview.local"
            class="space-y-2 rounded-lg border border-gray-200/80 bg-gray-50/70 p-3 text-xs"
          >
            <div>
              <dt class="text-gray-500">{{ browserTimezone }}</dt>
              <dd class="mt-0.5 font-mono text-gray-800">{{ localPreview.local }}</dd>
            </div>
            <div>
              <dt class="text-gray-500">UTC</dt>
              <dd class="mt-0.5 font-mono text-gray-800">{{ localPreview.utc }}</dd>
            </div>
          </dl>
          <p
            v-if="formError"
            role="alert"
            class="rounded-lg border border-red-200 bg-red-50 p-3 text-sm text-red-700"
          >
            {{ formError }}
          </p>
        </div>
        <DrawerFooter class="border-t border-gray-200/80 px-4 py-3.5 sm:flex-row sm:justify-end sm:px-6">
          <Button
            type="button"
            variant="outline"
            :disabled="formSaving"
            @click="formOpen = false"
          >
            {{ $t("common.cancel") }}
          </Button>
          <Button type="submit" :disabled="formSaving">
            <Loader2 v-if="formSaving" class="h-4 w-4 animate-spin" />
            <Plus v-else class="h-4 w-4" />
            {{ $t("pricingAdjustmentPage.actions.create") }}
          </Button>
        </DrawerFooter>
      </form>
    </DrawerContent>
  </Drawer>
</template>
