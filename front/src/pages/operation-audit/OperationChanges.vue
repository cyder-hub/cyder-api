<script setup lang="ts">
import { computed } from "vue";
import { RouterLink } from "vue-router";
import { useAppI18n, resolveIntlLocale } from "@/i18n";
import { currentAccountSubject } from "@/services/accountScope";
import type { Changes, OperationAssociation, OperationTarget } from "@/services/types/operationAudit";
import { associationLabel, financialRows, operationChangeRows, operationSetRows, operationTargetLocation, relatedAssociation, targetLabel, versionRows } from "./operationAuditPresentation";
const props = defineProps<{ changes: Changes; target: OperationTarget; associations: OperationAssociation[] }>();
const { t, locale } = useAppI18n();
const rows = computed(() => operationChangeRows(props.changes, props.associations, t, resolveIntlLocale(locale.value)));
const versions = computed(() => versionRows(props.target, props.changes.versions ?? [], props.associations, t));
const financial = computed(() => financialRows(props.changes.financial ?? [], t, props.target, props.associations));
const owner = computed(() => props.changes.owner ? relatedAssociation(props.changes.owner, props.associations) : undefined);
const ownerLocation = computed(() => owner.value ? operationTargetLocation(owner.value, currentAccountSubject()) : null);
const related = (target: OperationTarget) => { const value = relatedAssociation(target, props.associations); return value ? associationLabel(value, t) : `${targetLabel(target, t)} · ${t("operationAudit.unavailable")}`; };
const sets = computed(() => operationSetRows(props.changes, props.associations, t));
</script>

<template>
  <div class="flex min-w-0 flex-col gap-4" data-audit-changes>
    <p v-if="changes.owner" class="rounded-lg border border-gray-200/80 bg-gray-50/50 px-3 py-2 break-words text-xs text-gray-700">
      <span class="text-gray-500">{{ t("operationAudit.owner") }} · </span>
      <RouterLink v-if="ownerLocation && owner" :to="ownerLocation" class="font-medium text-gray-900 underline underline-offset-4">
        {{ associationLabel(owner, t) }}
      </RouterLink>
      <span v-else class="font-medium text-gray-900">{{ related(changes.owner) }}</span>
    </p>
    <dl v-if="rows.length" class="divide-y divide-gray-100 rounded-xl border border-gray-200/80 bg-white">
      <div v-for="(row, index) in rows" :key="index" class="flex min-w-0 flex-col gap-1 px-3.5 py-2.5 text-sm">
        <dt class="text-xs font-medium text-gray-500">{{ row.label }}</dt>
        <dd v-if="row.before !== undefined" class="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-xs">
          <span class="break-all rounded bg-gray-100 px-1.5 py-0.5 font-mono text-gray-600"><span class="sr-only">{{ t("operationAudit.before") }}: </span>{{ row.before }}</span>
          <span aria-hidden="true" class="text-gray-400">→</span>
          <span class="break-all rounded bg-gray-900/5 px-1.5 py-0.5 font-mono font-medium text-gray-900"><span class="sr-only">{{ t("operationAudit.after") }}: </span>{{ row.after }}</span>
        </dd>
        <dd v-else class="break-words text-xs text-gray-800">{{ row.value }}</dd>
      </div>
    </dl>
    <section
      v-for="(set, index) in sets"
      :key="index"
      class="flex min-w-0 flex-col gap-2 rounded-xl border border-gray-200/80 bg-white p-3.5 text-xs"
    >
      <h4 class="font-semibold text-gray-900">{{ set.label }}</h4>
      <ul v-if="set.added.length" class="flex flex-col gap-1">
        <li v-for="(value, item) in set.added" :key="item" class="break-words text-emerald-700">
          {{ t("operationAudit.added") }} · {{ value }}
        </li>
      </ul>
      <ul v-if="set.removed.length" class="flex flex-col gap-1 text-gray-500">
        <li v-for="(value, item) in set.removed" :key="item" class="break-words">
          {{ t("operationAudit.removed") }} · {{ value }}
        </li>
      </ul>
    </section>
    <section v-if="versions.length" class="flex min-w-0 flex-col gap-2 rounded-xl border border-gray-200/80 bg-white p-3.5" data-audit-versions>
      <h4 class="text-xs font-semibold text-gray-900">{{ t("operationAudit.versionTitle") }}</h4>
      <dl class="divide-y divide-gray-100 text-xs">
        <div v-for="(row, index) in versions" :key="index" class="flex min-w-0 flex-col gap-1 py-2 first:pt-0 last:pb-0">
          <dt class="text-gray-500">{{ row.label }}</dt>
          <dd v-if="row.before !== undefined" class="flex flex-wrap items-center gap-x-2 gap-y-1 font-mono">
            <span class="break-all text-gray-600">{{ row.before }}</span>
            <span aria-hidden="true" class="text-gray-400">→</span>
            <span class="break-all font-medium text-gray-900">{{ row.after }}</span>
          </dd>
          <dd v-else class="break-all font-mono text-gray-800">{{ row.value }}</dd>
        </div>
      </dl>
    </section>
    <section v-if="financial.length" class="flex min-w-0 flex-col gap-2 rounded-xl border border-gray-200/80 bg-white p-3.5" data-audit-financial>
      <h4 class="text-xs font-semibold text-gray-900">{{ t("operationAudit.financialTitle") }}</h4>
      <dl class="divide-y divide-gray-100 text-xs">
        <div v-for="(row, index) in financial" :key="index" class="flex min-w-0 flex-col gap-1 py-2 first:pt-0 last:pb-0">
          <dt class="text-gray-500">{{ row.label }}</dt>
          <dd class="break-all font-mono text-gray-900">{{ row.value }}</dd>
        </div>
      </dl>
    </section>
  </div>
</template>
