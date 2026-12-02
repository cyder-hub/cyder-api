<script setup lang="ts">
import { computed } from "vue";
import { useMediaQuery } from "@vueuse/core";
import { Loader2, RefreshCcw, X } from "lucide-vue-next";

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
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import type { LogicalModelAvailabilityData } from "@/services/types";
import type { UserKeyOption } from "@/services/types/users";

const props = defineProps<{
  canSelectKey: boolean;
  open: boolean;
  apiKeyId: number | null;
  apiKeys: UserKeyOption[];
  apiKeysLoading: boolean;
  apiKeysError: string | null;
  data: LogicalModelAvailabilityData | null;
  loading: boolean;
  stale: boolean;
  error: string | null;
}>();
const emit = defineEmits<{
  close: [];
  retry: [];
  retryApiKeys: [];
  selectApiKey: [apiKeyId: number | null];
}>();
const isDesktop = useMediaQuery("(min-width: 768px)");
const selectedKey = computed({
  get: () => String(props.apiKeyId ?? "NONE"),
  set: (value: string) => emit("selectApiKey", value === "NONE" ? null : Number(value)),
});
</script>

<template>
  <Drawer :open="open" :direction="isDesktop ? 'right' : 'bottom'" :handle-only="true" @update:open="(value) => !value && emit('close')">
    <DrawerContent
      data-vaul-no-drag
      class="select-text! flex max-h-[92dvh] flex-col border-gray-200 bg-white p-0 outline-none md:h-full md:max-h-full md:max-w-xl md:rounded-none"
    >
      <DrawerHeader class="flex flex-row items-start justify-between gap-3 border-b border-gray-200/80 px-4 py-4 text-left sm:px-6">
        <div class="min-w-0">
          <DrawerTitle class="text-base font-semibold text-gray-900">{{ $t("logicalModelPage.availability.title") }}</DrawerTitle>
          <DrawerDescription class="mt-0.5 truncate font-mono text-xs text-gray-500">{{ data?.logical_model.public_name }}</DrawerDescription>
        </div>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          class="h-8 w-8 shrink-0 text-gray-500 hover:text-gray-900"
          :aria-label="$t('common.close')"
          @click="emit('close')"
        >
          <X class="h-4 w-4" />
        </Button>
      </DrawerHeader>
      <div class="min-h-0 flex-1 space-y-4 overflow-y-auto px-4 py-5 sm:px-6" :aria-busy="loading">
        <div v-if="canSelectKey" class="space-y-1.5 rounded-xl border border-gray-200/80 bg-gray-50/60 p-3.5">
          <p class="text-xs font-medium text-gray-700">{{ $t("logicalModelPage.availability.apiKey") }}</p>
          <Select v-model="selectedKey" :disabled="apiKeysLoading">
            <SelectTrigger class="w-full bg-white"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="NONE">{{ $t("logicalModelPage.availability.apiKeyNotEvaluated") }}</SelectItem>
              <SelectItem v-for="option in apiKeys" :key="option.key.id" :value="String(option.key.id)">{{ option.owner.nickname || option.owner.username }} / {{ option.key.name }} · {{ option.key.key_mask }}</SelectItem>
            </SelectContent>
          </Select>
          <div v-if="apiKeysError" class="flex items-center gap-2 text-xs text-red-700" role="alert">
            <span>{{ apiKeysError }}</span>
            <Button variant="ghost" size="sm" @click="emit('retryApiKeys')">{{ $t("common.retry") }}</Button>
          </div>
        </div>

        <div v-if="loading && !data" class="space-y-3">
          <Skeleton class="h-20 w-full rounded-xl" />
          <Skeleton class="h-36 w-full rounded-xl" />
        </div>
        <div v-else-if="error && !data" role="alert" class="rounded-xl border border-red-200 bg-red-50 p-4 text-sm text-red-700">
          {{ error }}
        </div>
        <template v-else-if="data">
          <div v-if="error" role="alert" class="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-xs text-red-700">
            {{ error }}
          </div>
          <div class="space-y-4" :class="{ 'opacity-60 transition-opacity': loading }">
            <section class="space-y-3 rounded-xl border border-gray-200/80 bg-white p-4">
              <div class="flex items-center justify-between gap-2">
                <h3 class="text-sm font-semibold text-gray-900">{{ $t("modelPage.table.capabilities") }}</h3>
                <Badge
                  :class="data.logical_model.is_enabled ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-gray-200 bg-gray-100 text-gray-500'"
                  class="gap-1.5 font-medium"
                >
                  <span
                    class="h-1.5 w-1.5 shrink-0 rounded-full"
                    :class="data.logical_model.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
                  />
                  {{ data.logical_model.is_enabled ? $t("common.enabled") : $t("common.disabled") }}
                </Badge>
              </div>
              <div class="flex flex-wrap gap-1.5">
                <Badge v-for="capability in data.logical_model.effective_capabilities" :key="capability" variant="secondary" class="bg-gray-100 text-[11px] font-normal text-gray-700">
                  {{ $t(`modelCapabilities.items.${capability}.label`) }}
                </Badge>
              </div>
            </section>
            <section class="space-y-3 rounded-xl border border-gray-200/80 bg-white p-4">
              <h3 class="text-sm font-semibold text-gray-900">{{ $t("modelPage.table.operations") }}</h3>
              <div class="divide-y divide-gray-100">
                <div v-for="operation in data.logical_model.operations" :key="operation.operation" class="flex items-center justify-between py-2.5 text-sm">
                  <span class="text-gray-800">{{ $t(`modelOperations.${operation.operation}`) }}</span>
                  <Badge
                    :class="operation.executable ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-red-200 bg-red-50 text-red-700'"
                    class="gap-1.5 font-medium"
                  >
                    <span
                      class="h-1.5 w-1.5 shrink-0 rounded-full"
                      :class="operation.executable ? 'bg-emerald-500' : 'bg-red-500'"
                    />
                    {{ operation.executable ? $t("logicalModelPage.availability.executable") : $t("logicalModelPage.availability.blocked") }}
                  </Badge>
                </div>
              </div>
            </section>
            <section v-if="data.api_key_id !== null" class="space-y-3 rounded-xl border border-gray-200/80 bg-white p-4">
              <h3 class="text-sm font-semibold text-gray-900">{{ $t("logicalModelPage.availability.apiKeyResult") }}</h3>
              <dl class="grid grid-cols-2 gap-3 text-sm">
                <dt class="text-gray-500">{{ $t("logicalModelPage.availability.apiKeyActive") }}</dt>
                <dd class="text-right font-medium text-gray-900">{{ data.api_key_active ? $t("common.yes") : $t("common.no") }}</dd>
                <dt class="text-gray-500">{{ $t("logicalModelPage.availability.groupAccessAllowed") }}</dt>
                <dd class="text-right font-medium text-gray-900">{{ data.group_access_allowed ? $t("common.yes") : $t("common.no") }}</dd>
              </dl>
            </section>
            <p v-if="stale" class="text-xs text-gray-500">{{ $t("logicalModelPage.availability.stale") }}</p>
          </div>
        </template>
      </div>
      <DrawerFooter class="border-t border-gray-200/80 bg-white px-4 py-3.5 sm:flex-row sm:justify-end sm:px-6">
        <Button variant="outline" :disabled="loading" @click="emit('retry')">
          <Loader2 v-if="loading" class="mr-1.5 h-3.5 w-3.5 animate-spin" />
          <RefreshCcw v-else class="mr-1.5 h-3.5 w-3.5" />{{ $t("common.retry") }}
        </Button>
        <Button id="logical-availability-close" variant="ghost" class="text-gray-600" @click="emit('close')">{{ $t("common.close") }}</Button>
      </DrawerFooter>
    </DrawerContent>
  </Drawer>
</template>
