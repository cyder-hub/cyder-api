<script setup lang="ts">
import { computed, ref } from "vue";
import { Ban, Copy, Eye } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@/components/ui/collapsible";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import type { RateCardDetail } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { buildRateCardLifecycleCapabilities } from "../composables/rateCardEditState";
import RateCardVersionPreview from "./RateCardVersionPreview.vue";

const props = defineProps<{ detail: RateCardDetail; busy: boolean }>();
const emit = defineEmits<{
  reuseVersion: [versionId: number];
  cancelVersion: [versionId: number];
}>();

const historyOpen = ref(false);
const futureVersions = computed(() =>
  props.detail.versions.filter((version) => version.phase === "FUTURE"),
);
const historyVersions = computed(() =>
  props.detail.versions.filter(
    (version) => version.phase !== "CURRENT" && version.phase !== "FUTURE",
  ),
);
const capabilities = computed(() => buildRateCardLifecycleCapabilities(props.detail));
</script>

<template>
  <section data-rate-card-version-timeline class="flex flex-col gap-4 border-y border-border py-5">
    <div>
      <h2 class="text-base font-semibold text-gray-900">{{ $t("rateCardEditPage.timeline.title") }}</h2>
      <p class="mt-1 text-sm text-gray-500">{{ $t("rateCardEditPage.timeline.hint") }}</p>
    </div>

    <div v-if="futureVersions.length" data-rate-card-future class="space-y-3">
      <h3 class="text-sm font-semibold text-gray-800">{{ $t("rateCardEditPage.timeline.futureTitle") }}</h3>
      <article v-for="version in futureVersions" :key="version.id" class="rounded-lg border border-amber-200 bg-amber-50/40 p-4">
        <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
          <div class="min-w-0">
            <div class="flex flex-wrap items-center gap-2">
              <span class="font-mono text-sm font-semibold">v{{ version.version_no }}</span>
              <Badge variant="outline" class="font-mono text-xs">{{ $t(`rateCardVersion.phase.${version.phase}`) }}</Badge>
              <Popover>
                <PopoverTrigger as-child>
                  <Button variant="ghost" size="sm" class="h-7 px-2"><Eye data-icon="inline-start" />{{ $t("rateCardEditPage.timeline.preview") }}</Button>
                </PopoverTrigger>
                <PopoverContent align="start" class="w-fit min-w-[min(36rem,calc(100vw-2rem))] max-w-[min(56rem,calc(100vw-2rem))] p-4">
                  <RateCardVersionPreview :version="version" :currency="detail.currency_code" />
                </PopoverContent>
              </Popover>
            </div>
            <p class="mt-2 text-xs text-gray-600">{{ formatTimestamp(version.effective_from) }}</p>
          </div>
          <div class="grid grid-cols-1 gap-2 sm:flex">
            <Button size="sm" variant="outline" :disabled="busy" @click="emit('reuseVersion', version.id)"><Copy class="h-4 w-4" />{{ $t("rateCardEditPage.timeline.reuse") }}</Button>
            <Button v-if="capabilities.cancellableVersionIds.includes(version.id)" size="sm" variant="destructive" :disabled="busy" @click="emit('cancelVersion', version.id)"><Ban class="h-4 w-4" />{{ $t("rateCardEditPage.timeline.cancelFuture") }}</Button>
          </div>
        </div>
      </article>
    </div>

    <Collapsible v-if="historyVersions.length" v-model:open="historyOpen" data-rate-card-history class="rounded-lg border border-gray-200">
      <CollapsibleTrigger class="px-3 py-2 text-sm font-medium text-gray-700">
        <span class="flex items-center gap-2">
          {{ $t("rateCardEditPage.timeline.history") }}
          <Badge variant="outline" class="font-mono text-[10px]">{{ historyVersions.length }}</Badge>
        </span>
      </CollapsibleTrigger>
      <CollapsibleContent>
        <div class="divide-y divide-gray-100 border-t border-gray-100 px-4">
          <article v-for="version in historyVersions" :key="version.id" class="py-4 first:pt-4 last:pb-4">
            <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
              <div class="min-w-0">
                <div class="flex flex-wrap items-center gap-2">
                  <span class="font-mono text-sm font-semibold">v{{ version.version_no }}</span>
                  <Badge variant="outline" class="font-mono text-xs">{{ $t(`rateCardVersion.phase.${version.phase}`) }}</Badge>
                  <Popover>
                    <PopoverTrigger as-child>
                      <Button variant="ghost" size="sm" class="h-7 px-2"><Eye data-icon="inline-start" />{{ $t("rateCardEditPage.timeline.preview") }}</Button>
                    </PopoverTrigger>
                    <PopoverContent align="start" class="w-fit min-w-[min(36rem,calc(100vw-2rem))] max-w-[min(56rem,calc(100vw-2rem))] p-4">
                      <RateCardVersionPreview :version="version" :currency="detail.currency_code" />
                    </PopoverContent>
                  </Popover>
                </div>
                <p class="mt-2 text-xs text-gray-500">{{ formatTimestamp(version.effective_from) }}</p>
                <p v-if="version.cancellation_reason" class="mt-2 text-xs text-gray-600">{{ $t("rateCardEditPage.timeline.cancelledReason", { reason: version.cancellation_reason }) }}</p>
              </div>
              <Button size="sm" variant="outline" :disabled="busy" @click="emit('reuseVersion', version.id)"><Copy class="h-4 w-4" />{{ $t("rateCardEditPage.timeline.reuse") }}</Button>
            </div>
          </article>
        </div>
      </CollapsibleContent>
    </Collapsible>

    <div v-if="!futureVersions.length && !historyVersions.length" class="rounded-lg border border-dashed border-gray-200 py-8 text-center text-sm text-gray-500">
      {{ $t("rateCardEditPage.timeline.empty") }}
    </div>
  </section>
</template>
