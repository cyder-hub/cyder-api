<script setup lang="ts">
import { useI18n } from "vue-i18n";
import {
  Copy,
  Loader2,
  MoreHorizontal,
} from "lucide-vue-next";

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import type {
  ApiKeyDetail,
  ApiKeyReveal,
  ApiKeyRuntimeSnapshot,
  LogicalModelDetail,
} from "@/services/types";
import { maskedApiKey } from "../composables/useApiKeyDetail";
import ApiKeyGovernancePanel from "./ApiKeyGovernancePanel.vue";
import ApiKeyCreditPanel from "./ApiKeyCreditPanel.vue";
import ApiKeyConsumptionPanel from "./ApiKeyConsumptionPanel.vue";
import { Drawer, DrawerContent, DrawerHeader, DrawerTitle, DrawerFooter } from "@/components/ui/drawer";

defineProps<{
  open: boolean;
  detail: ApiKeyDetail | null;
  runtime: ApiKeyRuntimeSnapshot;
  detailLoading: boolean;
  secretReveal: ApiKeyReveal | null;
  providerNameById: Map<number, string>;
  modelNameById: Map<number, string>;
  logicalModels: LogicalModelDetail[];
}>();

defineEmits<{
  (event: "reveal", id: number): void;
  (event: "rotate", id: number): void;
  (event: "setSecret", id: number): void;
  (event: "edit", id: number): void;
  (event: "delete", id: number): void;
  (event: "copySecret", secret: string): void;
  (event: "closeSecret"): void;
  (event: "cost", id: number): void;
  (event: "creditChanged"): void;
  (event: "update:open", value: boolean): void;
}>();

const { t } = useI18n();
</script>

<template>
  <Drawer direction="right" :open="open" @update:open="$emit('update:open', $event)">
    <DrawerContent class="flex flex-col p-0 outline-none">
      <DrawerHeader class="border-b border-gray-100 px-4 py-4 sm:px-6">
        <DrawerTitle class="pr-8 text-base font-semibold text-gray-900 sm:text-lg">
          {{ detail ? detail.name : t("apiKeyPage.sections.detailTitle") }}
        </DrawerTitle>
      </DrawerHeader>

      <div class="min-h-0 flex-1 overflow-y-auto">
        <div class="border-b border-gray-100 px-4 py-4 sm:px-5">
          <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
            <div class="min-w-0">
              <p class="mt-1 text-xs leading-5 text-gray-500">
                {{
                  detail
                    ? maskedApiKey(detail)
                    : t("apiKeyPage.sections.detailDescription")
                }}
              </p>
            </div>

        <div v-if="detail" class="flex w-full flex-col gap-2 sm:w-auto sm:flex-row sm:flex-wrap sm:justify-end">
          <Button variant="outline" size="sm" @click="$emit('edit', detail.id)">
            {{ t("common.edit") }}
          </Button>
          <DropdownMenu>
            <DropdownMenuTrigger as-child>
              <Button variant="ghost" size="sm">
                {{ t("common.more") }}
                <MoreHorizontal class="ml-1 size-4" />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem v-if="detail.can_reveal" @select="$emit('reveal', detail.id)">
                {{ t("apiKeyPage.actions.reveal") }}
              </DropdownMenuItem>
              <DropdownMenuItem @select="$emit('rotate', detail.id)">
                {{ t("apiKeyPage.actions.rotate") }}
              </DropdownMenuItem>
              <DropdownMenuItem @select="$emit('setSecret', detail.id)">
                {{ t("apiKeyPage.actions.setSecret") }}
              </DropdownMenuItem>
              <DropdownMenuSeparator />
              <DropdownMenuItem class="text-destructive focus:text-destructive" @select="$emit('delete', detail.id)">
                {{ t("common.delete") }}
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
          </div>
          <p
            v-if="detail && !detail.can_reveal"
            class="mt-3 rounded-md border border-gray-200 bg-gray-50 px-3 py-2 text-xs leading-5 text-gray-500"
          >
            {{ t("apiKeyPage.secret.unavailable") }}
          </p>
        </div>

        <div v-if="detailLoading" class="flex items-center justify-center px-4 py-16 xl:flex-1">
      <Loader2 class="mr-2 h-5 w-5 animate-spin text-gray-400" />
      <span class="text-sm text-gray-500">
        {{ t("apiKeyPage.loadingDetail") }}
      </span>
    </div>

    <div v-else-if="!detail" class="px-4 py-16 text-center text-sm text-gray-500 xl:flex-1">
      {{ t("apiKeyPage.noSelection") }}
    </div>

    <div v-else class="space-y-6 px-4 py-4 sm:px-5 xl:min-h-0 xl:flex-1 xl:overflow-y-auto">
      <div
        v-if="secretReveal && secretReveal.id === detail.id"
        class="rounded-lg border border-gray-200 bg-gray-50 px-4 py-4"
      >
        <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
          <div>
            <h3 class="text-sm font-semibold text-gray-900">
              {{ t("apiKeyPage.secret.title") }}
            </h3>
          </div>
          <div class="flex gap-2">
            <Button
              variant="outline"
              size="sm"
              class="text-xs"
              @click="$emit('copySecret', secretReveal.api_key)"
            >
              <Copy class="mr-1 h-3.5 w-3.5" />
              {{ t("apiKeyPage.actions.copySecret") }}
            </Button>
            <Button
              variant="ghost"
              size="sm"
              class="text-xs text-gray-500"
              @click="$emit('closeSecret')"
            >
              {{ t("common.close") }}
            </Button>
          </div>
        </div>
        <Input
          readonly
          class="mt-3 font-mono text-sm"
          :model-value="secretReveal.api_key"
        />
      </div>

        <ApiKeyCreditPanel
          :summary="detail.credit_account"
          @changed="$emit('creditChanged')"
        />

        <ApiKeyConsumptionPanel
          :api-key-id="detail.id"
          :currency="detail.credit_account.currency_code"
        />

        <ApiKeyGovernancePanel
          :detail="detail"
          :runtime="runtime"
          :provider-name-by-id="providerNameById"
          :model-name-by-id="modelNameById"
          :logical-models="logicalModels"
        />
      </div>
      </div>
      <DrawerFooter class="border-t border-gray-100 px-4 py-4 sm:flex-row sm:justify-end sm:px-6">
        <Button variant="secondary" class="w-full sm:w-auto" @click="$emit('update:open', false)">
          {{ t("common.close") }}
        </Button>
      </DrawerFooter>
    </DrawerContent>
  </Drawer>
</template>
