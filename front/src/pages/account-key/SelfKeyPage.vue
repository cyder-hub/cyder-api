<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { onBeforeRouteLeave } from "vue-router";
import { getLocalTimeZone, parseDate, today, type DateValue } from "@internationalized/date";
import {
  AlertTriangle,
  CalendarDays,
  Check,
  Copy,
  KeyRound,
  Plus,
  RefreshCw,
  Trash2,
} from "lucide-vue-next";
import HelpHint from "@/components/HelpHint.vue";
import { createInitialRead } from "@/services/initialRead";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { selfQueryReason } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";
import { useAppI18n } from "@/i18n";
import { Calendar } from "@/components/ui/calendar";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Pagination,
  PaginationContent,
  PaginationEllipsis,
  PaginationFirst,
  PaginationItem,
  PaginationLast,
  PaginationNext,
  PaginationPrevious,
} from "@/components/ui/pagination";
import { Skeleton } from "@/components/ui/skeleton";
import { Textarea } from "@/components/ui/textarea";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import {
  accountVerificationState,
  onAccountScopeChange,
  onAccountVerificationChange,
} from "@/services/accountScope";
import { createSelfKey, listSelfKeys, revokeSelfKey, rotateSelfKey } from "@/services/selfKeys";
import type { SelfKey, SelfKeyPage } from "@/services/types/selfKeys";
import { confirm, toastController } from "@/services/uiFeedback";
import { formatTimestamp } from "@/utils/datetime";
import {
  buildSelfKeyCreate,
  canCreateKey,
  canRotateKey,
  createEphemeralKeySecret,
  keyCapacity,
} from "./keyState";

const { t, locale } = useAppI18n();
const PAGE_SIZE = 20;
const page = ref(1);
const keys = ref<SelfKeyPage | null>(null);
const loading = ref(true);
const failureReason = ref<SelfQueryReason>("UNAVAILABLE");
const error = ref<string | null>(null);
const busy = ref(false);
const createOpen = ref(false);
const name = ref("");
const description = ref("");
const expiresAt = ref("");
const expiryOpen = ref(false);
const copiedSecret = ref(false);
let copyTimer: ReturnType<typeof setTimeout> | null = null;

const EXPIRY_PRESETS = [
  { key: "days7", days: 7 },
  { key: "days30", days: 30 },
  { key: "days90", days: 90 },
  { key: "year1", days: 365 },
] as const;

const expiryDate = computed(() => (expiresAt.value ? parseDate(expiresAt.value) : undefined));
function chooseExpiry(value: DateValue | undefined): void {
  expiresAt.value = value?.toString() ?? "";
  expiryOpen.value = false;
}
function applyExpiryPreset(days: number): void {
  const target = today(getLocalTimeZone()).add({ days });
  expiresAt.value = target.toString();
  expiryOpen.value = false;
}

const formError = ref("");
const secret = createEphemeralKeySecret();
const issued = secret.issued;
const capacity = computed(() => (keys.value ? keyCapacity(keys.value) : "AVAILABLE"));
const capacityPercent = computed(() => {
  if (!keys.value || keys.value.max_keys_per_user <= 0) return 0;
  return Math.min(100, Math.round((keys.value.total / keys.value.max_keys_per_user) * 100));
});
const capacityBarClass = computed(() => {
  if (capacity.value === "OVER_LIMIT") return "bg-red-500";
  if (capacity.value === "AT_LIMIT") return "bg-amber-500";
  return "bg-gray-900";
});

let controller: AbortController | null = null;
let readPage = 0;

function resetCopyFeedback(): void {
  if (copyTimer !== null) {
    clearTimeout(copyTimer);
    copyTimer = null;
  }
  copiedSecret.value = false;
}
function resetDraft(): void {
  name.value = "";
  description.value = "";
  expiresAt.value = "";
  expiryOpen.value = false;
  formError.value = "";
}
function clearSensitive(): void {
  controller?.abort();
  keys.value = null;
  error.value = null;
  failureReason.value = "UNAVAILABLE";
  resetCopyFeedback();
  secret.clear();
  createOpen.value = false;
  resetDraft();
}

async function load(): Promise<void> {
  if (accountVerificationState().pending) return;
  if (controller && readPage === page.value) return;
  controller?.abort();
  const current = new AbortController();
  controller = current;
  readPage = page.value;
  loading.value = true;
  error.value = null;
  failureReason.value = "UNAVAILABLE";
  try {
    const result = await listSelfKeys(PAGE_SIZE, (page.value - 1) * PAGE_SIZE, current.signal);
    if (current.signal.aborted) return;
    if (result.total > 0 && result.items.length === 0 && page.value > 1) {
      page.value -= 1;
      void load();
      return;
    }
    keys.value = result;
  } catch (failure) {
    if (!current.signal.aborted) {
      error.value = t("selfKeys.loadFailed");
      failureReason.value = selfQueryReason(failure);
    }
  } finally {
    if (controller === current) {
      controller = null;
      loading.value = false;
    }
  }
}

async function create(): Promise<void> {
  if (!keys.value || !canCreateKey(keys.value) || busy.value) return;
  const payload = buildSelfKeyCreate(name.value, description.value, expiresAt.value, Date.now());
  if (!payload) {
    formError.value = t("selfKeys.invalidDraft");
    return;
  }
  formError.value = "";
  const started = secret.epoch();
  busy.value = true;
  try {
    const result = await createSelfKey(payload);
    if (!secret.accept(result, started)) return;
    resetCopyFeedback();
    createOpen.value = false;
    resetDraft();
    await load();
  } catch {
    if (secret.epoch() !== started) return;
    toastController.warn(t("selfKeys.commandUncertain"));
    await load();
  } finally {
    busy.value = false;
  }
}

async function rotate(key: SelfKey): Promise<void> {
  if (!keys.value || !canRotateKey(keys.value, key) || busy.value) return;
  const accepted = await confirm({
    title: t("selfKeys.rotateConfirm", { name: key.name }),
    description: t("selfKeys.rotateImpact"),
    confirmText: t("selfKeys.rotate"),
  });
  if (!accepted) return;
  const started = secret.epoch();
  busy.value = true;
  try {
    const result = await rotateSelfKey(key.id, key.revision);
    if (!secret.accept(result, started)) return;
    resetCopyFeedback();
    await load();
  } catch {
    if (secret.epoch() !== started) return;
    toastController.warn(t("selfKeys.commandUncertain"));
    await load();
  } finally {
    busy.value = false;
  }
}

async function revoke(key: SelfKey): Promise<void> {
  if (busy.value) return;
  const accepted = await confirm({
    title: t("selfKeys.revokeConfirm", { name: key.name }),
    description: t("selfKeys.revokeImpact"),
    confirmText: t("selfKeys.revoke"),
  });
  if (!accepted) return;
  const started = secret.epoch();
  busy.value = true;
  try {
    await revokeSelfKey(key.id, key.revision);
    if (secret.epoch() !== started) return;
    toastController.success(t("selfKeys.revoked"));
    await load();
  } catch {
    if (secret.epoch() !== started) return;
    toastController.warn(t("selfKeys.commandUncertain"));
    await load();
  } finally {
    busy.value = false;
  }
}

async function copySecret(): Promise<void> {
  const value = issued.value?.api_key;
  if (!value) return;
  const started = secret.epoch();
  try {
    if (!navigator.clipboard?.writeText) throw new Error("clipboard unavailable");
    await navigator.clipboard.writeText(value);
    if (started === secret.epoch()) {
      copiedSecret.value = true;
      if (copyTimer !== null) clearTimeout(copyTimer);
      copyTimer = setTimeout(() => {
        copiedSecret.value = false;
        copyTimer = null;
      }, 1500);
      toastController.success(t("selfKeys.copied"));
    }
  } catch {
    if (started === secret.epoch()) toastController.error(t("selfKeys.copyFailed"));
  }
}

function acknowledgeSecret(): void {
  resetCopyFeedback();
  secret.clear();
}

function statusPillClass(status: SelfKey["status"]): string {
  if (status === "ACTIVE") return "bg-emerald-50/90 text-emerald-700";
  if (status === "EXPIRED") return "bg-amber-50/90 text-amber-700";
  return "bg-gray-100 text-gray-600";
}
function statusDotClass(status: SelfKey["status"]): string {
  if (status === "ACTIVE") return "bg-emerald-500";
  if (status === "EXPIRED") return "bg-amber-500";
  return "bg-gray-400";
}

function changePage(next: number): void {
  page.value = next;
  void load();
}

const stopScope = onAccountScopeChange(clearSensitive);
const initialRead = createInitialRead(load, () => accountVerificationState().pending);
const stopVerification = onAccountVerificationChange((state) => {
  if (state.pending) {
    controller?.abort();
    controller = null;
    loading.value = false;
    resetCopyFeedback();
    secret.clear();
    createOpen.value = false;
    resetDraft();
  } else {
    initialRead();
  }
});
onMounted(initialRead);
onBeforeRouteLeave(() => { clearSensitive(); controller?.abort(); });
onBeforeUnmount(() => {
  stopScope();
  stopVerification();
  clearSensitive();
  controller?.abort();
});
watch(createOpen, (open) => {
  if (!open) resetDraft();
});
</script>

<template>
  <CrudPageLayout
    data-self-keys
    :title="t('selfKeys.title')"
    :loading="loading && !keys"
    :error="error"
    header-class="min-h-9"
  >
    <template #actions>
      <div class="mr-auto flex min-w-0 items-center gap-2.5">
        <div
          class="flex min-w-0 items-center gap-1.5 text-xs font-medium text-gray-600 tabular-nums sm:text-sm"
          data-self-key-capacity
        >
          <Skeleton v-if="loading && !keys" class="h-4 w-32" />
          <template v-else-if="keys">
            <span>{{ t("selfKeys.capacity", { count: keys.total, max: keys.max_keys_per_user }) }}</span>
            <HelpHint
              v-if="capacity !== 'AVAILABLE'"
              :label="t('selfKeys.title')"
              :content="t(capacity === 'AT_LIMIT' ? 'selfKeys.atLimit' : 'selfKeys.overLimit')"
            />
          </template>
        </div>
        <div
          v-if="keys && keys.max_keys_per_user > 0"
          class="hidden h-1.5 w-16 overflow-hidden rounded-full bg-gray-100 sm:block"
          aria-hidden="true"
        >
          <div
            class="h-full rounded-full transition-all duration-300"
            :class="capacityBarClass"
            :style="{ width: `${capacityPercent}%` }"
          />
        </div>
      </div>

      <Button
        size="sm"
        class="h-9 min-h-0 sm:h-9 sm:min-h-0 gap-1.5 rounded-lg bg-gray-900 px-3.5 text-xs font-medium text-white shadow-none hover:bg-gray-800"
        :disabled="!keys || !canCreateKey(keys) || busy"
        data-open-key-create
        @click="createOpen = true"
      >
        <Plus class="size-3.5" aria-hidden="true" />
        <span>{{ t("selfKeys.create") }}</span>
      </Button>
    </template>

    <!-- Zero-Jump Initial Loading Skeleton -->
    <template #loading>
      <span role="status" class="sr-only">{{ t("common.loading") }}</span>
      <div class="overflow-hidden rounded-lg border border-gray-200 bg-white">
        <Table class="text-sm">
          <TableHeader>
            <TableRow class="bg-gray-50/90 hover:bg-gray-50/90">
              <TableHead class="text-xs font-medium text-gray-500">{{ t("selfKeys.name") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("selfKeys.keyMask") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("selfKeys.description") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("selfKeys.createdAt") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("selfKeys.expiresAt") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("selfKeys.statusLabel") }}</TableHead>
              <TableHead class="text-right text-xs font-medium text-gray-500">{{ t("common.actions") }}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow v-for="index in 4" :key="index">
              <TableCell><Skeleton class="h-4 w-28" /></TableCell>
              <TableCell><Skeleton class="h-5 w-36 rounded-md" /></TableCell>
              <TableCell><Skeleton class="h-4 w-40" /></TableCell>
              <TableCell><Skeleton class="h-3.5 w-28" /></TableCell>
              <TableCell><Skeleton class="h-3.5 w-24" /></TableCell>
              <TableCell><Skeleton class="h-5 w-14 rounded-full" /></TableCell>
              <TableCell class="text-right">
                <div class="flex justify-end gap-1.5">
                  <Skeleton class="h-7 w-14 rounded-md" />
                  <Skeleton class="h-7 w-14 rounded-md" />
                </div>
              </TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>
    </template>

    <template #error>
      <SelfErrorNotice
        context="query"
        :reason="failureReason"
        :title="t('selfKeys.loadFailed')"
        retry-read
        @retry="load"
      />
    </template>

    <div v-if="keys" class="flex min-w-0 flex-col gap-4">
      <span v-if="loading" role="status" class="sr-only">{{ t("common.loading") }}</span>

      <!-- Empty State -->
      <div
        v-if="keys.total === 0"
        class="flex flex-col items-center justify-center rounded-xl border border-gray-100 bg-gray-50/50 py-16 text-center transition-opacity duration-150"
        :class="loading && 'pointer-events-none opacity-60'"
      >
        <KeyRound class="h-9 w-9 stroke-1 text-gray-300" aria-hidden="true" />
        <p class="mt-2.5 text-sm font-medium text-gray-500">{{ t("selfKeys.empty") }}</p>
        <Button
          v-if="canCreateKey(keys)"
          variant="outline"
          size="sm"
          class="mt-4 h-8 min-h-0 sm:h-8 sm:min-h-0 gap-1.5 rounded-lg border-gray-200 bg-white px-3 text-xs font-medium text-gray-800 shadow-none hover:bg-gray-50"
          :disabled="busy"
          @click="createOpen = true"
        >
          <Plus class="size-3.5" aria-hidden="true" />
          <span>{{ t("selfKeys.create") }}</span>
        </Button>
      </div>

      <!-- Framed Key Table -->
      <div
        v-else
        class="overflow-hidden rounded-lg border border-gray-200 bg-white transition-opacity duration-150"
        :class="loading && 'pointer-events-none opacity-60'"
      >
        <Table class="text-sm" data-self-key-table>
          <TableHeader>
            <TableRow class="bg-gray-50/90 hover:bg-gray-50/90">
              <TableHead class="text-xs font-medium text-gray-500">{{ t("selfKeys.name") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("selfKeys.keyMask") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("selfKeys.description") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("selfKeys.createdAt") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("selfKeys.expiresAt") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("selfKeys.statusLabel") }}</TableHead>
              <TableHead class="text-right text-xs font-medium text-gray-500">{{ t("common.actions") }}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow
              v-for="key in keys.items"
              :key="key.id"
              class="transition-colors hover:bg-gray-50/60"
              data-self-key-row
            >
              <TableCell class="max-w-48 align-middle whitespace-normal break-words text-xs font-medium text-gray-900 sm:text-[13px]">
                {{ key.name }}
              </TableCell>
              <TableCell class="align-middle whitespace-nowrap">
                <span class="inline-flex rounded-md bg-gray-100/80 px-2 py-0.5 font-mono text-[11px] text-gray-700">
                  {{ key.key_mask }}
                </span>
              </TableCell>
              <TableCell class="max-w-64 align-middle whitespace-normal break-words text-xs text-gray-500">
                <Tooltip v-if="key.description && key.description.length > 48" :delay-duration="250">
                  <TooltipTrigger as-child>
                    <span class="line-clamp-2">{{ key.description }}</span>
                  </TooltipTrigger>
                  <TooltipContent class="max-w-xs rounded-md bg-gray-900 px-2.5 py-1.5 text-xs text-white shadow-sm">
                    {{ key.description }}
                  </TooltipContent>
                </Tooltip>
                <span v-else-if="key.description">{{ key.description }}</span>
                <span v-else class="text-gray-300">/</span>
              </TableCell>
              <TableCell class="align-middle whitespace-nowrap font-mono text-[11px] text-gray-500 tabular-nums">
                {{ formatTimestamp(key.created_at, locale) }}
              </TableCell>
              <TableCell class="align-middle whitespace-nowrap text-[11px] tabular-nums">
                <span v-if="key.expires_at === null" class="text-gray-400">
                  {{ t("selfKeys.neverExpires") }}
                </span>
                <span
                  v-else
                  class="font-mono"
                  :class="key.status === 'EXPIRED' ? 'font-medium text-amber-700' : 'text-gray-600'"
                >
                  {{ formatTimestamp(key.expires_at, locale) }}
                </span>
              </TableCell>
              <TableCell class="align-middle whitespace-nowrap">
                <Badge
                  variant="secondary"
                  class="inline-flex items-center gap-1.5 rounded-full border-0 px-2 py-0 text-[11px] leading-5 font-medium"
                  :class="statusPillClass(key.status)"
                >
                  <span class="size-1.5 rounded-full" :class="statusDotClass(key.status)" aria-hidden="true" />
                  <span>{{ t(`selfKeys.status.${key.status}`) }}</span>
                </Badge>
              </TableCell>
              <TableCell class="align-middle whitespace-nowrap">
                <div class="flex items-center justify-end gap-1">
                  <Button
                    variant="ghost"
                    size="sm"
                    class="h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 rounded-md px-2 text-xs font-medium text-gray-600 hover:bg-gray-100 hover:text-gray-900"
                    :disabled="busy || !canRotateKey(keys, key)"
                    @click="rotate(key)"
                  >
                    <RefreshCw class="size-3" aria-hidden="true" />
                    <span>{{ t("selfKeys.rotate") }}</span>
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    class="h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 rounded-md px-2 text-xs font-medium text-red-600 hover:bg-red-50 hover:text-red-700"
                    :disabled="busy"
                    @click="revoke(key)"
                  >
                    <Trash2 class="size-3" aria-hidden="true" />
                    <span>{{ t("selfKeys.revoke") }}</span>
                  </Button>
                </div>
              </TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>

      <Pagination
        v-if="keys.total > PAGE_SIZE"
        v-slot="{ page: current }"
        :total="keys.total"
        :items-per-page="PAGE_SIZE"
        :page="page"
        :sibling-count="1"
        show-edges
        @update:page="changePage"
      >
        <PaginationContent v-slot="{ items }">
          <PaginationFirst />
          <PaginationPrevious />
          <template v-for="(item, index) in items" :key="index">
            <PaginationItem v-if="item.type === 'page'" :value="item.value" :is-active="item.value === current">
              {{ item.value }}
            </PaginationItem>
            <PaginationEllipsis v-else :index="index" />
          </template>
          <PaginationNext />
          <PaginationLast />
        </PaginationContent>
      </Pagination>
    </div>

    <template #modals>
      <!-- Create Key Dialog -->
      <Dialog :open="createOpen" @update:open="createOpen = $event">
        <DialogContent
          class="gap-0 overflow-hidden rounded-xl border-gray-200/90 bg-white p-0 shadow-lg [padding-bottom:0] sm:max-w-md sm:gap-0 sm:p-0 sm:[padding-bottom:0]"
        >
          <DialogHeader class="border-b border-gray-100 px-5 py-3.5 text-left">
            <DialogTitle class="text-sm font-semibold tracking-tight text-gray-900">
              {{ t("selfKeys.create") }}
            </DialogTitle>
          </DialogHeader>

          <form id="self-key-create" class="space-y-4 px-5 py-4" @submit.prevent="create">
            <div class="space-y-1.5">
              <Label for="self-key-name" class="text-xs font-medium text-gray-700">
                {{ t("selfKeys.name") }}
              </Label>
              <Input
                id="self-key-name"
                v-model="name"
                maxlength="120"
                required
                :placeholder="t('selfKeys.namePlaceholder')"
                class="h-9 bg-white text-sm"
              />
            </div>

            <div class="space-y-1.5">
              <Label for="self-key-description" class="text-xs font-medium text-gray-700">
                {{ t("selfKeys.description") }}
              </Label>
              <Textarea
                id="self-key-description"
                v-model="description"
                maxlength="500"
                rows="3"
                :placeholder="t('selfKeys.descriptionPlaceholder')"
                class="resize-none bg-white text-sm"
              />
            </div>

            <div class="space-y-1.5">
              <div class="flex items-center gap-1">
                <Label for="self-key-expiry" class="text-xs font-medium text-gray-700">
                  {{ t("selfKeys.expiresAt") }}
                </Label>
                <HelpHint :label="t('common.details')" :content="t('selfKeys.expiryHelp')" />
              </div>

              <Popover v-model:open="expiryOpen">
                <PopoverTrigger as-child>
                  <Button
                    id="self-key-expiry"
                    type="button"
                    variant="outline"
                    class="h-9 min-h-0 sm:h-9 sm:min-h-0 w-full justify-start gap-2 rounded-md border-gray-200 bg-white px-3 text-sm font-normal shadow-none hover:bg-gray-50"
                    :class="expiresAt ? 'font-mono text-gray-900' : 'text-gray-400'"
                  >
                    <CalendarDays class="size-3.5 shrink-0 text-gray-400" aria-hidden="true" />
                    <span class="truncate">{{ expiresAt || t("selfKeys.neverExpires") }}</span>
                  </Button>
                </PopoverTrigger>
                <PopoverContent
                  align="start"
                  class="w-auto overflow-hidden rounded-xl border-gray-200/90 bg-white p-0 shadow-md"
                  :collision-padding="12"
                  data-self-key-expiry-calendar
                >
                  <div class="grid grid-cols-4 gap-1 border-b border-gray-100 bg-gray-50/60 p-1.5">
                    <Button
                      v-for="preset in EXPIRY_PRESETS"
                      :key="preset.key"
                      type="button"
                      variant="ghost"
                      size="sm"
                      class="h-7 min-h-0 sm:h-7 sm:min-h-0 rounded-md px-1.5 text-[11px] font-medium text-gray-600 hover:bg-white hover:text-gray-900 hover:shadow-2xs"
                      @click="applyExpiryPreset(preset.days)"
                    >
                      {{ t(`selfKeys.expiryPresets.${preset.key}`) }}
                    </Button>
                  </div>
                  <Calendar
                    :model-value="expiryDate"
                    :min-value="today(getLocalTimeZone())"
                    :locale="locale"
                    layout="month-and-year"
                    @update:model-value="chooseExpiry($event as DateValue | undefined)"
                  />
                  <div class="flex items-center justify-between border-t border-gray-100 bg-gray-50/40 px-2.5 py-1.5">
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      class="h-7 min-h-0 sm:h-7 sm:min-h-0 px-2 text-xs text-gray-500 hover:bg-gray-100 hover:text-gray-900"
                      :disabled="!expiresAt"
                      @click="chooseExpiry(undefined)"
                    >
                      {{ t("common.clear") }}
                    </Button>
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      class="h-7 min-h-0 sm:h-7 sm:min-h-0 px-2 text-xs text-gray-500 hover:bg-gray-100 hover:text-gray-900"
                      @click="expiryOpen = false"
                    >
                      {{ t("common.close") }}
                    </Button>
                  </div>
                </PopoverContent>
              </Popover>
            </div>

            <p v-if="formError" role="alert" class="rounded-md bg-red-50 px-3 py-2 text-xs text-red-700">
              {{ formError }}
            </p>
          </form>

          <DialogFooter class="flex-row justify-end gap-2 border-t border-gray-100 bg-gray-50/50 px-5 py-3">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              class="h-8 min-h-0 sm:h-8 sm:min-h-0 px-3 text-xs text-gray-600 hover:bg-gray-100 hover:text-gray-900"
              :disabled="busy"
              @click="createOpen = false"
            >
              {{ t("common.cancel") }}
            </Button>
            <Button
              type="submit"
              form="self-key-create"
              size="sm"
              class="h-8 min-h-0 sm:h-8 sm:min-h-0 rounded-md bg-gray-900 px-3.5 text-xs font-medium text-white shadow-none hover:bg-gray-800"
              :disabled="busy"
            >
              {{ t("selfKeys.create") }}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <!-- One-Time Secret Issued Dialog -->
      <Dialog :open="issued !== null" @update:open="(open) => { if (!open) acknowledgeSecret(); }">
        <DialogContent
          :show-close-button="false"
          class="gap-0 overflow-hidden rounded-xl border-gray-200/90 bg-white p-0 shadow-lg [padding-bottom:0] sm:max-w-md sm:gap-0 sm:p-0 sm:[padding-bottom:0]"
          @escape-key-down.prevent
          @pointer-down-outside.prevent
          @interact-outside.prevent
        >
          <DialogHeader class="flex-row items-center gap-2.5 border-b border-gray-100 px-5 py-3.5 text-left">
            <span class="inline-flex size-7 shrink-0 items-center justify-center rounded-lg bg-emerald-50 text-emerald-700">
              <KeyRound class="size-3.5" aria-hidden="true" />
            </span>
            <DialogTitle class="text-sm font-semibold tracking-tight text-gray-900">
              {{ t("selfKeys.secretTitle") }}
            </DialogTitle>
          </DialogHeader>

          <div class="space-y-3.5 px-5 py-4">
            <div class="flex items-start gap-2 rounded-lg border border-amber-200/80 bg-amber-50/70 px-3 py-2.5 text-xs leading-5 text-amber-800">
              <AlertTriangle class="mt-0.5 size-3.5 shrink-0 text-amber-600" aria-hidden="true" />
              <p>{{ t("selfKeys.secretOneTime") }}</p>
            </div>
            <Textarea
              v-if="issued"
              :model-value="issued.api_key"
              readonly
              autocomplete="off"
              spellcheck="false"
              rows="3"
              class="resize-none rounded-lg border-gray-200 bg-gray-50/90 font-mono text-xs leading-5 break-all text-gray-900 focus-visible:ring-0"
            />
          </div>

          <DialogFooter class="flex-row justify-end gap-2 border-t border-gray-100 bg-gray-50/50 px-5 py-3">
            <Button
              type="button"
              variant="outline"
              size="sm"
              class="h-8 min-h-0 sm:h-8 sm:min-h-0 gap-1.5 rounded-md border-gray-200 bg-white px-3 text-xs font-medium text-gray-800 shadow-none hover:bg-gray-50"
              @click="copySecret"
            >
              <Check v-if="copiedSecret" class="size-3.5 text-emerald-600" aria-hidden="true" />
              <Copy v-else class="size-3.5 text-gray-400" aria-hidden="true" />
              <span>{{ t("selfKeys.copy") }}</span>
            </Button>
            <Button
              type="button"
              size="sm"
              class="h-8 min-h-0 sm:h-8 sm:min-h-0 rounded-md bg-gray-900 px-3.5 text-xs font-medium text-white shadow-none hover:bg-gray-800"
              @click="acknowledgeSecret"
            >
              {{ t("selfKeys.acknowledge") }}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </template>
  </CrudPageLayout>
</template>
