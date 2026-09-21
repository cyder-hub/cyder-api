<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import HelpHint from "@/components/HelpHint.vue";
import type { RequestRecordListItem } from "@/services/types";
import { buildRecordModelIdentity } from "../composables/recordModelIdentity";

const props = withDefaults(
  defineProps<{
    record: RequestRecordListItem;
    side?: "top" | "right" | "bottom" | "left";
    align?: "start" | "center" | "end";
  }>(),
  { side: "right", align: "start" },
);

const { t } = useI18n();
const identity = computed(() => buildRecordModelIdentity(props.record));
</script>

<template>
  <span
    v-if="identity.hasDetails"
    class="flex shrink-0"
    @click.stop
    @keydown.stop
  >
    <HelpHint
      :label="t('recordPage.table.modelIdentityHelp')"
      :side="props.side"
      :align="props.align"
      content-class="w-64"
    >
      <dl class="space-y-2">
        <div v-if="identity.logicalModelName">
          <dt class="text-xs text-gray-500">
            {{ t("recordPage.table.logicalModel") }}
          </dt>
          <dd class="break-all font-mono text-xs text-gray-900">
            {{ identity.logicalModelName }}
          </dd>
        </div>
        <div v-if="identity.physicalModelName">
          <dt class="text-xs text-gray-500">
            {{ t("recordPage.table.physicalModel") }}
          </dt>
          <dd class="break-all font-mono text-xs text-gray-900">
            {{ identity.physicalModelName }}
          </dd>
        </div>
        <div v-if="identity.upstreamModelName">
          <dt class="text-xs text-gray-500">
            {{ t("recordPage.table.upstreamModel") }}
          </dt>
          <dd class="break-all font-mono text-xs text-gray-900">
            {{ identity.upstreamModelName }}
          </dd>
        </div>
      </dl>
    </HelpHint>
  </span>
</template>
