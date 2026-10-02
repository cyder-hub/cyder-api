<script setup lang="ts">
import { computed } from "vue";
import { useMediaQuery } from "@vueuse/core";
import { Loader2, RefreshCcw } from "lucide-vue-next";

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
  <Drawer :open="open" :direction="isDesktop ? 'right' : 'bottom'" @update:open="(value) => !value && emit('close')">
    <DrawerContent class="flex max-h-[92dvh] flex-col border-gray-200 bg-white p-0 outline-none md:h-full md:max-h-full md:max-w-xl md:rounded-none">
      <DrawerHeader class="border-b border-gray-100 px-4 py-4 text-left sm:px-6">
        <DrawerTitle>{{ $t("logicalModelPage.availability.title") }}</DrawerTitle>
        <DrawerDescription>{{ data?.logical_model.public_name }}</DrawerDescription>
      </DrawerHeader>
      <div class="min-h-0 flex-1 space-y-5 overflow-y-auto px-4 py-5 sm:px-6" :aria-busy="loading">
        <div v-if="canSelectKey" class="space-y-1.5">
          <p class="text-sm font-medium text-gray-900">{{ $t("logicalModelPage.availability.apiKey") }}</p>
          <Select v-model="selectedKey" :disabled="apiKeysLoading">
            <SelectTrigger class="w-full"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="NONE">{{ $t("logicalModelPage.availability.apiKeyNotEvaluated") }}</SelectItem>
              <SelectItem v-for="option in apiKeys" :key="option.key.id" :value="String(option.key.id)">{{ option.owner.nickname || option.owner.username }} / {{ option.key.name }} · {{ option.key.key_prefix }}••••{{ option.key.key_last4 }}</SelectItem>
            </SelectContent>
          </Select>
          <div v-if="apiKeysError" class="flex items-center gap-2 text-sm text-red-700" role="alert">
            <span>{{ apiKeysError }}</span>
            <Button variant="ghost" size="sm" @click="emit('retryApiKeys')">{{ $t("common.retry") }}</Button>
          </div>
        </div>

        <div v-if="loading" class="flex items-center justify-center py-12 text-gray-500">
          <Loader2 class="mr-2 h-5 w-5 animate-spin" />{{ $t("common.loading") }}
        </div>
        <div v-else-if="error" role="alert" class="rounded-lg border border-red-200 bg-red-50 p-4 text-sm text-red-700">
          {{ error }}
        </div>
        <template v-else-if="data">
          <section class="space-y-3">
            <div class="flex items-center justify-between">
              <h3 class="text-sm font-semibold text-gray-900">{{ $t("modelPage.table.capabilities") }}</h3>
              <Badge :variant="data.logical_model.is_enabled ? 'secondary' : 'outline'">
                {{ data.logical_model.is_enabled ? $t("common.enabled") : $t("common.disabled") }}
              </Badge>
            </div>
            <div class="flex flex-wrap gap-1.5">
              <Badge v-for="capability in data.logical_model.effective_capabilities" :key="capability" variant="secondary" class="text-[11px]">
                {{ $t(`modelCapabilities.items.${capability}.label`) }}
              </Badge>
            </div>
          </section>
          <section class="space-y-3 border-t border-gray-100 pt-4">
            <h3 class="text-sm font-semibold text-gray-900">{{ $t("modelPage.table.operations") }}</h3>
            <div class="divide-y divide-gray-100">
              <div v-for="operation in data.logical_model.operations" :key="operation.operation" class="flex items-center justify-between py-2 text-sm">
                <span>{{ $t(`modelOperations.${operation.operation}`) }}</span>
                <Badge :variant="operation.executable ? 'secondary' : 'outline'">
                  {{ operation.executable ? $t("logicalModelPage.availability.executable") : $t("logicalModelPage.availability.blocked") }}
                </Badge>
              </div>
            </div>
          </section>
          <section v-if="data.api_key_id !== null" class="space-y-3 border-t border-gray-100 pt-4">
            <h3 class="text-sm font-semibold text-gray-900">{{ $t("logicalModelPage.availability.apiKeyResult") }}</h3>
            <dl class="grid grid-cols-2 gap-3 text-sm">
              <dt class="text-gray-500">{{ $t("logicalModelPage.availability.apiKeyActive") }}</dt>
              <dd class="text-right">{{ data.api_key_active ? $t("common.yes") : $t("common.no") }}</dd>
              <dt class="text-gray-500">{{ $t("logicalModelPage.availability.groupAccessAllowed") }}</dt>
              <dd class="text-right">{{ data.group_access_allowed ? $t("common.yes") : $t("common.no") }}</dd>
            </dl>
          </section>
          <p v-if="stale" class="text-xs text-gray-500">{{ $t("logicalModelPage.availability.stale") }}</p>
        </template>
      </div>
      <DrawerFooter class="border-t border-gray-100 bg-white px-4 py-3 sm:flex-row sm:justify-end sm:px-6">
        <Button variant="outline" :disabled="loading" @click="emit('retry')">
          <RefreshCcw class="mr-1.5 h-4 w-4" />{{ $t("common.retry") }}
        </Button>
        <Button id="logical-availability-close" variant="ghost" class="text-gray-600" @click="emit('close')">{{ $t("common.close") }}</Button>
      </DrawerFooter>
    </DrawerContent>
  </Drawer>
</template>
