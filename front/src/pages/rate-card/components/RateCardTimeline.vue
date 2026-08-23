<script setup lang="ts">
import { Ban, Copy, FilePlus2 } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { RateCardDetail } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { buildRateCardLifecycleCapabilities } from "../composables/rateCardEditState";

const props = defineProps<{ detail: RateCardDetail; busy: boolean }>();
const emit = defineEmits<{
  createDraft: [versionId: number];
  cancelVersion: [versionId: number];
  copyVersion: [versionId: number];
}>();

const capabilities = () => buildRateCardLifecycleCapabilities(props.detail);
</script>

<template>
  <section class="space-y-4 rounded-xl border border-gray-200 bg-white p-4 sm:p-6">
    <div>
      <h2 class="text-base font-semibold text-gray-900">{{ $t("rateCardEditPage.timeline.title") }}</h2>
      <p class="mt-1 text-sm text-gray-500">{{ $t("rateCardEditPage.timeline.hint") }}</p>
    </div>
    <div v-if="!detail.versions.length" class="rounded-lg border border-dashed border-gray-200 py-8 text-center text-sm text-gray-500">
      {{ $t("rateCardEditPage.timeline.empty") }}
    </div>
    <div class="space-y-3">
      <article v-for="version in detail.versions" :key="version.id" class="rounded-xl border border-gray-200 p-3 sm:p-4">
        <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
          <div>
            <div class="flex flex-wrap items-center gap-2">
              <span class="font-semibold text-gray-900">v{{ version.version_number }}</span>
              <Badge variant="outline">{{ $t(`rateCardVersion.state.${version.state}`) }}</Badge>
              <Badge variant="outline" class="bg-gray-50">{{ $t(`rateCardVersion.phase.${version.phase}`) }}</Badge>
            </div>
            <p class="mt-2 text-xs text-gray-500">
              {{ version.effective_from === null ? $t("rateCardEditPage.timeline.notScheduled") : formatTimestamp(version.effective_from) }}
              · {{ $t("rateCardEditPage.timeline.revision", { revision: version.revision }) }}
            </p>
            <p class="mt-1 text-xs text-gray-500">
              {{ $t("rateCardEditPage.timeline.configSummary", {
                items: version.config.base?.items.length ?? 0,
                tiers: version.config.tiers.length,
                windows: version.config.tou_windows.length,
              }) }}
            </p>
          </div>
          <div class="grid grid-cols-1 gap-2 sm:flex">
            <Button
              v-if="capabilities().canCreateDraft && version.state !== 'DRAFT'"
              size="sm"
              variant="outline"
              :disabled="busy"
              @click="emit('createDraft', version.id)"
            >
              <FilePlus2 class="h-4 w-4" />
              {{ $t("rateCardEditPage.timeline.createDraft") }}
            </Button>
            <Button size="sm" variant="outline" :disabled="busy" @click="emit('copyVersion', version.id)">
              <Copy class="h-4 w-4" />
              {{ $t("rateCardEditPage.timeline.copy") }}
            </Button>
            <Button
              v-if="capabilities().cancellableVersionIds.includes(version.id)"
              size="sm"
              variant="destructive"
              :disabled="busy"
              @click="emit('cancelVersion', version.id)"
            >
              <Ban class="h-4 w-4" />
              {{ $t("rateCardEditPage.timeline.cancelFuture") }}
            </Button>
          </div>
        </div>
      </article>
    </div>
  </section>
</template>
