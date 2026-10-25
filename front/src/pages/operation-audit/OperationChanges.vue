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
  <div class="flex min-w-0 flex-col gap-5" data-audit-changes>
    <p v-if="changes.owner" class="break-words text-sm"><span class="text-muted-foreground">{{ t('operationAudit.owner') }} · </span><RouterLink v-if="ownerLocation && owner" :to="ownerLocation" class="underline underline-offset-4">{{ associationLabel(owner, t) }}</RouterLink><span v-else>{{ related(changes.owner) }}</span></p>
    <dl v-if="rows.length" class="flex min-w-0 flex-col gap-4">
      <div v-for="(row, index) in rows" :key="index" class="flex min-w-0 flex-col gap-1 text-sm">
        <dt class="font-medium">{{ row.label }}</dt>
        <dd v-if="row.before !== undefined" class="flex min-w-0 flex-wrap items-start gap-x-3 gap-y-1"><span class="break-all text-muted-foreground"><span class="sr-only">{{ t('operationAudit.before') }}: </span>{{ row.before }}</span><span aria-hidden="true">→</span><span class="break-all"><span class="sr-only">{{ t('operationAudit.after') }}: </span>{{ row.after }}</span></dd>
        <dd v-else class="break-words text-muted-foreground">{{ row.value }}</dd>
      </div>
    </dl>
    <section v-for="(set, index) in sets" :key="index" class="flex min-w-0 flex-col gap-2 text-sm">
      <h4 class="font-medium">{{ set.label }}</h4>
      <ul v-if="set.added.length" class="flex flex-col gap-1"><li v-for="(value, item) in set.added" :key="item" class="break-words">{{ t('operationAudit.added') }} · {{ value }}</li></ul>
      <ul v-if="set.removed.length" class="flex flex-col gap-1 text-muted-foreground"><li v-for="(value, item) in set.removed" :key="item" class="break-words">{{ t('operationAudit.removed') }} · {{ value }}</li></ul>
    </section>
    <section v-if="versions.length" class="flex min-w-0 flex-col gap-3" data-audit-versions>
      <h4 class="text-sm font-medium">{{ t('operationAudit.versionTitle') }}</h4>
      <dl class="flex flex-col gap-3 text-sm"><div v-for="(row, index) in versions" :key="index" class="flex min-w-0 flex-col gap-1"><dt class="text-muted-foreground">{{ row.label }}</dt><dd v-if="row.before !== undefined" class="flex flex-wrap gap-x-3 gap-y-1"><span class="break-all">{{ row.before }}</span><span aria-hidden="true">→</span><span class="break-all">{{ row.after }}</span></dd><dd v-else class="break-all">{{ row.value }}</dd></div></dl>
    </section>
    <section v-if="financial.length" class="flex min-w-0 flex-col gap-3" data-audit-financial>
      <h4 class="text-sm font-medium">{{ t('operationAudit.financialTitle') }}</h4>
      <dl class="flex flex-col gap-2 text-sm"><div v-for="(row, index) in financial" :key="index" class="flex min-w-0 flex-col gap-1"><dt class="text-muted-foreground">{{ row.label }}</dt><dd class="break-all font-mono text-xs">{{ row.value }}</dd></div></dl>
    </section>
  </div>
</template>
