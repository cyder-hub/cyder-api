<script setup lang="ts">
import { computed } from "vue";
import { useAppI18n } from "@/i18n";
import { Badge } from "@/components/ui/badge";
import type { SensitiveContentSummaryV1 } from "@/services/types/sensitiveContentSummary";
import { sensitiveSummaryView } from "./summaryView";

const props = defineProps<{
  summary: SensitiveContentSummaryV1 | null | undefined;
}>();
const { t } = useAppI18n();
const view = computed(() => sensitiveSummaryView(props.summary));
</script>

<template>
  <section
    class="flex flex-col gap-3 border-b border-border pb-5"
    data-sensitive-content-summary
  >
    <h3 class="text-sm font-semibold">{{ t("sensitiveSummary.title") }}</h3>
    <p v-if="view.state === 'ABSENT'" class="text-sm text-muted-foreground">
      {{ t("sensitiveSummary.absent") }}
    </p>
    <p
      v-else-if="view.state === 'INVALID'"
      class="text-sm text-muted-foreground"
    >
      {{ t("sensitiveSummary.invalid") }}
    </p>
    <template v-else>
      <div class="flex flex-wrap items-center gap-2">
        <Badge variant="secondary" data-sensitive-summary-status>{{
          t(`sensitiveSummary.status.${view.status}`)
        }}</Badge>
        <p
          v-if="view.policyRevision !== null"
          class="text-xs text-muted-foreground"
        >
          {{
            t("sensitiveSummary.revision", { revision: view.policyRevision })
          }}
        </p>
      </div>
      <p class="text-xs text-muted-foreground">
        {{ t(`sensitiveSummary.statusHelp.${view.status}`) }}
      </p>
      <dl class="grid grid-cols-2 gap-x-4 gap-y-3 text-sm sm:grid-cols-4">
        <div>
          <dt class="text-xs text-muted-foreground">
            {{ t("sensitiveSummary.candidates") }}
          </dt>
          <dd class="mt-1 font-mono" data-sensitive-candidates>
            {{ view.candidates }}
          </dd>
        </div>
        <div>
          <dt class="text-xs text-muted-foreground">
            {{ t("sensitiveSummary.replacements") }}
          </dt>
          <dd class="mt-1 font-mono" data-sensitive-replacements>
            {{ view.replacements }}
          </dd>
        </div>
        <div>
          <dt class="text-xs text-muted-foreground">
            {{ t("sensitiveSummary.mappings") }}
          </dt>
          <dd class="mt-1 font-mono" data-sensitive-mappings>
            {{ view.mappings }}
          </dd>
        </div>
        <div>
          <dt class="text-xs text-muted-foreground">
            {{ t("sensitiveSummary.restorations") }}
          </dt>
          <dd class="mt-1 font-mono" data-sensitive-restorations>
            {{ view.restorations }}
          </dd>
        </div>
      </dl>
      <p
        v-if="view.failureReason"
        class="text-sm"
        data-sensitive-summary-reason
      >
        {{ t(`sensitiveSummary.reasons.${view.failureReason}`) }}
      </p>
      <div v-if="view.rules.length" class="flex flex-col gap-3 pt-2">
        <h4 class="text-xs font-medium text-muted-foreground">
          {{ t("sensitiveSummary.rules") }}
        </h4>
        <div
          v-for="rule in view.rules"
          :key="`${rule.kind}:${rule.id}:${rule.action}`"
          class="flex flex-col gap-1 border-b border-border pb-2 text-xs"
        >
          <div class="flex flex-wrap items-center gap-2">
            <span>{{
              rule.presetId
                ? t(`sensitiveContent.presetNames.${rule.presetId}`)
                : t("sensitiveSummary.exactRule")
            }}</span
            ><Badge variant="outline">{{
              t(`sensitiveContent.actions.${rule.action}`)
            }}</Badge>
          </div>
          <p class="break-all font-mono text-muted-foreground">{{ rule.id }}</p>
          <p>
            {{
              t("sensitiveContent.ruleCounts", {
                candidates: rule.candidates,
                replacements: rule.replacements,
              })
            }}
          </p>
        </div>
      </div>
    </template>
  </section>
</template>
