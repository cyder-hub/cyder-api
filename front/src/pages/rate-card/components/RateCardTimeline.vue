<script setup lang="ts">
import { Ban, Copy } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { RateCardDetail } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { buildRateCardLifecycleCapabilities } from "../composables/rateCardEditState";

const props = defineProps<{ detail: RateCardDetail; busy: boolean }>();
const emit = defineEmits<{
  reuseVersion: [versionId: number];
  cancelVersion: [versionId: number];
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
    <div class="divide-y divide-gray-100">
      <article v-for="version in detail.versions" :key="version.id" class="py-4 first:pt-0 last:pb-0">
        <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
          <div class="min-w-0">
            <div class="flex flex-wrap items-center gap-2">
              <span class="font-semibold text-gray-900">v{{ version.version_no }}</span>
              <Badge variant="outline" class="font-mono text-xs">{{ $t(`rateCardVersion.phase.${version.phase}`) }}</Badge>
              <Badge variant="outline" class="font-mono text-xs">schema {{ version.pricing_schema_version }}</Badge>
            </div>
            <p class="mt-2 text-xs text-gray-500">{{ formatTimestamp(version.effective_from) }}</p>
            <p class="mt-1 break-all font-mono text-xs text-gray-400">{{ version.payload_hash }}</p>
            <p v-if="version.cancellation_reason" class="mt-2 text-xs text-gray-600">
              {{ $t("rateCardEditPage.timeline.cancelledReason", { reason: version.cancellation_reason }) }}
            </p>
          </div>
          <div class="grid grid-cols-1 gap-2 sm:flex">
            <Button size="sm" variant="outline" :disabled="busy" @click="emit('reuseVersion', version.id)">
              <Copy class="h-4 w-4" />{{ $t("rateCardEditPage.timeline.reuse") }}
            </Button>
            <Button
              v-if="capabilities().cancellableVersionIds.includes(version.id)"
              size="sm"
              variant="destructive"
              :disabled="busy"
              @click="emit('cancelVersion', version.id)"
            >
              <Ban class="h-4 w-4" />{{ $t("rateCardEditPage.timeline.cancelFuture") }}
            </Button>
          </div>
        </div>
      </article>
    </div>
  </section>
</template>
