<script setup lang="ts">
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger } from "@/components/ui/accordion";
import { Badge } from "@/components/ui/badge";
import type { RequestPatchVariantAggregate } from "@/services/types";
import { formatRequestPatchValueForDisplay } from "@/utils/requestPatch";
defineProps<{ patches: RequestPatchVariantAggregate[] }>();
</script>
<template>
  <Accordion type="multiple" class="divide-y divide-gray-100 rounded-lg border border-gray-100">
    <AccordionItem
      v-for="patch in patches"
      :key="patch.variant.id"
      :value="String(patch.variant.id)"
      :data-provider-patch="patch.variant.id"
      class="border-b-0 px-3.5"
    >
      <AccordionTrigger class="min-w-0 py-3 text-left hover:no-underline">
        <span class="flex min-w-0 flex-1 flex-wrap items-center gap-2 break-all">
          <span class="font-mono text-xs font-semibold text-gray-900">
            {{ patch.variant.request_contract }}<span v-if="patch.variant.current_suffix" class="text-gray-500"> · {{ patch.variant.current_suffix }}</span>
          </span>
          <Badge variant="outline" class="border-gray-200/80 bg-gray-50/80 text-[11px] font-normal text-gray-600">
            {{ patch.variant.model_id === null ? $t('providerDetail.providerScope') : $t('providerDetail.modelScope', { id: patch.variant.model_id }) }}
          </Badge>
          <Badge
            :class="patch.variant.is_enabled ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-gray-200 bg-gray-100 text-gray-500'"
            class="gap-1.5 text-[11px] font-medium"
          >
            <span
              class="h-1.5 w-1.5 shrink-0 rounded-full"
              :class="patch.variant.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
            />
            {{ $t(patch.variant.is_enabled ? 'common.enabled' : 'common.disabled') }}
          </Badge>
          <span class="text-xs text-gray-500">{{ $t(`requestPatchVariant.applicability.${patch.variant.applicability}`) }}</span>
        </span>
      </AccordionTrigger>
      <AccordionContent class="pb-3.5">
        <p class="mb-2.5 text-xs text-gray-500">{{ $t('providerDetail.directoryExposure') }}: {{ $t(patch.variant.expose_in_models ? 'common.enabled' : 'common.disabled') }}</p>
        <ol class="space-y-2.5">
          <li
            v-for="rule in patch.rules"
            :key="rule.ordinal"
            class="min-w-0 space-y-1.5 rounded-lg border border-gray-200/80 bg-gray-50/60 p-3"
            data-provider-patch-rule
          >
            <p class="break-all font-mono text-xs font-medium text-gray-900">{{ rule.placement }} · {{ rule.operation }} · {{ rule.target }}</p>
            <pre v-if="rule.operation !== 'REMOVE'" class="rounded-md border border-gray-200/60 bg-white px-2.5 py-2 whitespace-pre-wrap break-all font-mono text-xs text-gray-800">{{ formatRequestPatchValueForDisplay(rule.value_json) }}</pre>
            <p v-if="rule.description" class="whitespace-pre-wrap break-words text-xs text-gray-500">{{ rule.description }}</p>
          </li>
        </ol>
      </AccordionContent>
    </AccordionItem>
  </Accordion>
</template>
