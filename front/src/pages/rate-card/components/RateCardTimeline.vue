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
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import type { RateCardDetail } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import {
  buildRateCardLifecycleCapabilities,
  rateCardVersionProjections,
} from "../composables/rateCardEditState";
import RateCardVersionPreview from "./RateCardVersionPreview.vue";

const props = defineProps<{ detail: RateCardDetail; busy: boolean }>();
const emit = defineEmits<{
  reuseVersion: [versionId: number];
  cancelVersion: [versionId: number];
}>();
const historyOpen = ref(false);
const projections = computed(() => rateCardVersionProjections(props.detail));
const future = computed(() =>
  projections.value.filter((entry) => entry.phase === "FUTURE"),
);
const history = computed(() =>
  projections.value.filter(
    (entry) => entry.phase === "HISTORICAL" || entry.phase === "CANCELLED",
  ),
);
const capabilities = computed(() =>
  buildRateCardLifecycleCapabilities(props.detail),
);
</script>

<template>
  <section
    data-rate-card-version-timeline
    class="space-y-4 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5"
  >
    <div>
      <h2 class="text-sm font-semibold text-gray-900">
        {{ $t("rateCardEditPage.timeline.title") }}
      </h2>
      <p class="mt-1 text-xs text-gray-500">
        {{ $t("rateCardEditPage.timeline.hint") }}
      </p>
    </div>
    <div v-if="future.length" data-rate-card-future class="space-y-2.5">
      <h3 class="text-xs font-semibold uppercase tracking-wider text-gray-500">
        {{ $t("rateCardEditPage.timeline.futureTitle") }} ({{ future.length }})
      </h3>
      <article
        v-for="entry in future"
        :key="entry.version.id"
        class="rounded-xl border border-amber-200/80 bg-amber-50/40 p-3.5"
      >
        <div
          class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between"
        >
          <div class="flex flex-wrap items-center gap-2">
            <span class="font-mono text-sm font-semibold text-gray-900">
              {{ formatTimestamp(entry.version.effective_from) }}
            </span>
            <Badge class="gap-1.5 border-amber-200 bg-amber-50 font-medium text-amber-800">
              <span class="h-1.5 w-1.5 shrink-0 rounded-full bg-amber-500" />
              {{ $t(`rateCardVersion.phase.${entry.phase}`) }}
            </Badge>
            <Popover>
              <PopoverTrigger as-child>
                <Button variant="ghost" size="sm" class="h-7 min-h-0 px-2 text-xs text-gray-700 sm:h-7 sm:min-h-0">
                  <Eye class="h-3.5 w-3.5" />{{ $t("rateCardEditPage.timeline.preview") }}
                </Button>
              </PopoverTrigger>
              <PopoverContent
                class="max-h-[80vh] w-[min(52rem,calc(100vw-2rem))] overflow-y-auto"
              >
                <RateCardVersionPreview
                  :version="entry.version"
                  :currency="detail.currency_code"
                />
              </PopoverContent>
            </Popover>
          </div>
          <div class="flex flex-wrap gap-2">
            <Button
              size="sm"
              variant="outline"
              class="bg-white"
              @click="emit('reuseVersion', entry.version.id)"
            >
              <Copy class="h-3.5 w-3.5" />{{ $t("rateCardEditPage.timeline.reuse") }}
            </Button>
            <Button
              v-if="
                capabilities.cancellableVersionIds.includes(entry.version.id)
              "
              size="sm"
              variant="destructive"
              :disabled="busy"
              @click="emit('cancelVersion', entry.version.id)"
            >
              <Ban class="h-3.5 w-3.5" />{{ $t("rateCardEditPage.timeline.cancelFuture") }}
            </Button>
          </div>
        </div>
      </article>
    </div>
    <Collapsible
      v-if="history.length"
      v-model:open="historyOpen"
      data-rate-card-history
      class="rounded-xl border border-gray-200/80 bg-gray-50/40"
    >
      <CollapsibleTrigger
        class="w-full px-3.5 py-2.5 text-left text-xs font-semibold text-gray-700 hover:text-gray-950"
      >
        {{ $t("rateCardEditPage.timeline.history") }} ({{ history.length }})
      </CollapsibleTrigger>
      <CollapsibleContent>
        <div class="space-y-2.5 border-t border-gray-200/70 p-3">
          <article
            v-for="entry in history"
            :key="entry.version.id"
            class="rounded-lg border border-gray-200/80 bg-white p-3"
          >
            <div
              class="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between"
            >
              <div>
                <div class="flex flex-wrap items-center gap-2">
                  <span class="font-mono text-sm font-semibold text-gray-900">
                    {{ formatTimestamp(entry.version.effective_from) }}
                  </span>
                  <Badge
                    :class="
                      entry.phase === 'CANCELLED'
                        ? 'border-red-200 bg-red-50 text-red-700'
                        : 'border-gray-200 bg-gray-100 text-gray-600'
                    "
                    class="gap-1.5 font-medium"
                  >
                    <span
                      class="h-1.5 w-1.5 shrink-0 rounded-full"
                      :class="entry.phase === 'CANCELLED' ? 'bg-red-500' : 'bg-gray-400'"
                    />
                    {{ $t(`rateCardVersion.phase.${entry.phase}`) }}
                  </Badge>
                </div>
                <p
                  v-if="entry.version.cancellation_reason"
                  class="mt-1 text-xs text-gray-500"
                >
                  {{ entry.version.cancellation_reason }}
                </p>
              </div>
              <div class="flex flex-wrap gap-2">
                <Popover>
                  <PopoverTrigger as-child>
                    <Button variant="ghost" size="sm" class="h-8 px-2.5 text-xs text-gray-700">
                      <Eye class="h-3.5 w-3.5" />{{ $t("rateCardEditPage.timeline.preview") }}
                    </Button>
                  </PopoverTrigger>
                  <PopoverContent
                    class="max-h-[80vh] w-[min(52rem,calc(100vw-2rem))] overflow-y-auto"
                  >
                    <RateCardVersionPreview
                      :version="entry.version"
                      :currency="detail.currency_code"
                    />
                  </PopoverContent>
                </Popover>
                <Button
                  size="sm"
                  variant="outline"
                  @click="emit('reuseVersion', entry.version.id)"
                >
                  <Copy class="h-3.5 w-3.5" />{{ $t("rateCardEditPage.timeline.reuse") }}
                </Button>
              </div>
            </div>
          </article>
        </div>
      </CollapsibleContent>
    </Collapsible>
  </section>
</template>
