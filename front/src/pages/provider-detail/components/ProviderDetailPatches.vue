<script setup lang="ts">
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger } from "@/components/ui/accordion";
import { Badge } from "@/components/ui/badge";
import type { RequestPatchVariantAggregate } from "@/services/types";
import { formatRequestPatchValueForDisplay } from "@/utils/requestPatch";
defineProps<{ patches: RequestPatchVariantAggregate[] }>();
</script>
<template>
  <Accordion type="multiple">
    <AccordionItem v-for="patch in patches" :key="patch.variant.id" :value="String(patch.variant.id)" :data-provider-patch="patch.variant.id">
      <AccordionTrigger class="min-w-0 text-left">
        <span class="flex min-w-0 flex-1 flex-wrap items-center gap-2 break-all">
          <span class="font-mono text-xs">{{ patch.variant.request_contract }}<span v-if="patch.variant.current_suffix"> · {{ patch.variant.current_suffix }}</span></span>
          <span class="text-xs text-muted-foreground">{{ patch.variant.model_id === null ? $t('providerDetail.providerScope') : $t('providerDetail.modelScope', { id: patch.variant.model_id }) }}</span>
          <Badge variant="outline">{{ $t(patch.variant.is_enabled ? 'common.enabled' : 'common.disabled') }}</Badge>
          <span class="text-xs text-muted-foreground">{{ $t(`requestPatchVariant.applicability.${patch.variant.applicability}`) }}</span>
        </span>
      </AccordionTrigger>
      <AccordionContent>
        <p class="mb-2 text-xs text-muted-foreground">{{ $t('providerDetail.directoryExposure') }}: {{ $t(patch.variant.expose_in_models ? 'common.enabled' : 'common.disabled') }}</p>
        <ol class="space-y-3">
          <li v-for="rule in patch.rules" :key="rule.ordinal" class="min-w-0 space-y-1 rounded-md border p-3" data-provider-patch-rule>
            <p class="break-all font-mono text-xs">{{ rule.placement }} · {{ rule.operation }} · {{ rule.target }}</p>
            <pre v-if="rule.operation !== 'REMOVE'" class="whitespace-pre-wrap break-all font-mono text-xs">{{ formatRequestPatchValueForDisplay(rule.value_json) }}</pre>
            <p v-if="rule.description" class="whitespace-pre-wrap break-words text-xs text-muted-foreground">{{ rule.description }}</p>
          </li>
        </ol>
      </AccordionContent>
    </AccordionItem>
  </Accordion>
</template>
