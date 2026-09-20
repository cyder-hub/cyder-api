<script setup lang="ts">
import { useI18n } from "vue-i18n";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import type { ModelSummaryItem } from "@/services/types";

defineProps<{
  models: ModelSummaryItem[];
  logicalNamesByModelId: Map<number, string[]>;
}>();

defineEmits<{
  open: [id: number];
}>();

const { t } = useI18n();

</script>

<template>
  <div class="app-table-region overflow-hidden rounded-lg border border-border bg-background">
    <Table scroll>
      <TableHeader sticky>
        <TableRow class="bg-muted/50 hover:bg-muted/50">
          <TableHead>{{ t("modelPage.table.model") }}</TableHead>
          <TableHead>{{ t("modelPage.table.realModel") }}</TableHead>
          <TableHead>{{ t("modelPage.table.capabilities") }}</TableHead>
          <TableHead>{{ t("modelPage.table.operations") }}</TableHead>
          <TableHead>{{ t("modelPage.logicalNames") }}</TableHead>
          <TableHead class="text-right">{{ t("common.actions") }}</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        <TableRow v-for="model in models" :key="model.id">
          <TableCell class="font-mono text-sm font-medium">{{ model.public_name }}</TableCell>
          <TableCell class="font-mono text-xs text-muted-foreground">
            {{ model.upstream_model_name || t("common.notAvailable") }}
          </TableCell>
          <TableCell>
            <div class="flex max-w-md flex-wrap gap-1.5">
              <Badge v-for="capability in model.capabilities" :key="capability" variant="outline" class="text-[11px]">
                {{ t(`modelCapabilities.items.${capability}.label`) }}
              </Badge>
            </div>
          </TableCell>
          <TableCell>
            <div class="flex flex-wrap gap-1.5">
              <Badge
                v-for="operation in model.channel_operations.filter((item) => item.executable)"
                :key="operation.operation"
                variant="secondary"
                class="text-[11px]"
              >
                {{ t(`modelOperations.${operation.operation}`) }}
              </Badge>
            </div>
          </TableCell>
          <TableCell>
            <template v-if="logicalNamesByModelId.get(model.id)?.length">
              <div class="flex items-center gap-1.5">
                <span class="max-w-48 truncate text-sm">{{ logicalNamesByModelId.get(model.id)?.[0] }}</span>
                <Popover v-if="(logicalNamesByModelId.get(model.id)?.length ?? 0) > 1">
                  <PopoverTrigger as-child>
                    <Button variant="outline" size="sm">+{{ (logicalNamesByModelId.get(model.id)?.length ?? 1) - 1 }}</Button>
                  </PopoverTrigger>
                  <PopoverContent class="w-64">
                    <ul class="flex flex-col gap-2 text-sm">
                      <li v-for="name in logicalNamesByModelId.get(model.id)" :key="name" class="break-all font-mono text-xs">
                        {{ name }}
                      </li>
                    </ul>
                  </PopoverContent>
                </Popover>
              </div>
            </template>
          </TableCell>
          <TableCell>
            <div class="flex items-center justify-end gap-1">
              <Button variant="ghost" size="sm" @click="$emit('open', model.id)">{{ t("common.edit") }}</Button>
            </div>
          </TableCell>
        </TableRow>
      </TableBody>
    </Table>
  </div>
</template>
