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
    class="space-y-4 rounded-xl border border-gray-200 bg-white p-4 sm:p-5"
  >
    <div>
      <h2 class="text-base font-semibold text-gray-900">
        {{ $t("rateCardEditPage.timeline.title") }}
      </h2>
      <p class="mt-1 text-sm text-gray-500">
        {{ $t("rateCardEditPage.timeline.hint") }}
      </p>
    </div>
    <div v-if="future.length" data-rate-card-future class="space-y-3">
      <h3 class="text-sm font-semibold text-gray-800">
        {{ $t("rateCardEditPage.timeline.futureTitle") }}
      </h3>
      <article
        v-for="entry in future"
        :key="entry.version.id"
        class="rounded-lg border border-amber-200 bg-amber-50/40 p-4"
      >
        <div
          class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between"
        >
          <div>
            <div class="flex flex-wrap items-center gap-2">
              <span class="font-mono font-semibold"
                >{{ new Date(entry.version.effective_from).toLocaleString() }}</span
              ><Badge variant="outline">{{
                $t(`rateCardVersion.phase.${entry.phase}`)
              }}</Badge
              ><Popover
                ><PopoverTrigger as-child
                  ><Button variant="ghost" size="sm"
                    ><Eye />{{
                      $t("rateCardEditPage.timeline.preview")
                    }}</Button
                  ></PopoverTrigger
                ><PopoverContent
                  class="max-h-[80vh] w-[min(52rem,calc(100vw-2rem))] overflow-y-auto"
                  ><RateCardVersionPreview
                    :version="entry.version"
                    :currency="detail.currency_code" /></PopoverContent
              ></Popover>
            </div>
            <p class="mt-2 text-xs text-gray-600">
              {{ formatTimestamp(entry.version.effective_from) }}
            </p>
          </div>
          <div class="flex gap-2">
            <Button
              size="sm"
              variant="outline"
              @click="emit('reuseVersion', entry.version.id)"
              ><Copy />{{ $t("rateCardEditPage.timeline.reuse") }}</Button
            ><Button
              v-if="
                capabilities.cancellableVersionIds.includes(entry.version.id)
              "
              size="sm"
              variant="destructive"
              :disabled="busy"
              @click="emit('cancelVersion', entry.version.id)"
              ><Ban />{{ $t("rateCardEditPage.timeline.cancelFuture") }}</Button
            >
          </div>
        </div>
      </article>
    </div>
    <Collapsible
      v-if="history.length"
      v-model:open="historyOpen"
      data-rate-card-history
      class="rounded-lg border border-gray-200"
      ><CollapsibleTrigger
        class="w-full px-3 py-2 text-left text-sm font-medium"
        >{{ $t("rateCardEditPage.timeline.history") }} ({{
          history.length
        }})</CollapsibleTrigger
      ><CollapsibleContent
        ><div class="space-y-3 border-t border-gray-100 p-3">
          <article
            v-for="entry in history"
            :key="entry.version.id"
            class="rounded-lg bg-gray-50 p-3"
          >
            <div
              class="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between"
            >
              <div>
                <div class="flex items-center gap-2">
                  <span class="font-mono font-semibold"
                    >{{ new Date(entry.version.effective_from).toLocaleString() }}</span
                  ><Badge variant="outline">{{
                    $t(`rateCardVersion.phase.${entry.phase}`)
                  }}</Badge>
                </div>
                <p class="mt-1 text-xs text-gray-500">
                  {{ formatTimestamp(entry.version.effective_from) }}
                </p>
                <p
                  v-if="entry.version.cancellation_reason"
                  class="mt-1 text-xs text-gray-500"
                >
                  {{ entry.version.cancellation_reason }}
                </p>
              </div>
              <div class="flex gap-2">
                <Popover
                  ><PopoverTrigger as-child
                    ><Button variant="ghost" size="sm"
                      ><Eye />{{
                        $t("rateCardEditPage.timeline.preview")
                      }}</Button
                    ></PopoverTrigger
                  ><PopoverContent
                    class="max-h-[80vh] w-[min(52rem,calc(100vw-2rem))] overflow-y-auto"
                    ><RateCardVersionPreview
                      :version="entry.version"
                      :currency="
                        detail.currency_code
                      " /></PopoverContent></Popover
                ><Button
                  size="sm"
                  variant="outline"
                  @click="emit('reuseVersion', entry.version.id)"
                  ><Copy />{{ $t("rateCardEditPage.timeline.reuse") }}</Button
                >
              </div>
            </div>
          </article>
        </div></CollapsibleContent
      ></Collapsible
    >
  </section>
</template>
