<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { AlertCircle, Loader2 } from "lucide-vue-next";

import SectionHeader from "@/components/SectionHeader.vue";
import { Badge } from "@/components/ui/badge";
import { Table, TableBody, TableCaption, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import type { TaskSupervision } from "@/services/types";
import type {
  DashboardFormatDateTime,
  DashboardTaskFailureCategoryLabel,
  DashboardTaskPolicyClass,
  DashboardTaskPolicyLabel,
  DashboardTaskStateClass,
  DashboardTaskStateLabel,
} from "../types";

const props = defineProps<{
  loading: boolean;
  error: string | null;
  taskSupervision: TaskSupervision;
  formatDateTime: DashboardFormatDateTime;
  taskPolicyBadgeClass: DashboardTaskPolicyClass;
  taskPolicyLabel: DashboardTaskPolicyLabel;
  taskStateBadgeClass: DashboardTaskStateClass;
  taskStateLabel: DashboardTaskStateLabel;
  taskFailureCategoryLabel: DashboardTaskFailureCategoryLabel;
}>();

const { t: $t } = useI18n();
</script>

<template>
  <section class="rounded-lg border border-gray-200 bg-white">
    <SectionHeader
      :title="$t('dashboard.taskSupervision.title')"
      class="border-b border-gray-100 px-4 py-4 sm:px-6"
    >
      <template #meta>
        <p
          v-if="props.taskSupervision.evaluated_at > 0"
          class="mt-1 text-xs text-gray-400"
        >
          {{
            $t("dashboard.taskSupervision.evaluatedAt", {
              time: props.formatDateTime(props.taskSupervision.evaluated_at),
            })
          }}
        </p>
      </template>
      <template #actions>
        <template
          v-if="
            !props.loading &&
            !props.error &&
            props.taskSupervision.tasks.length > 0
          "
        >
          <Badge variant="outline" class="border-gray-200 bg-white text-gray-700">
            {{ $t("dashboard.taskSupervision.summary.total") }}
            <span class="font-mono">{{ props.taskSupervision.summary.total }}</span>
          </Badge>
          <Badge
            variant="outline"
            :class="props.taskStateBadgeClass('RUNNING')"
          >
            {{ $t("dashboard.taskSupervision.summary.running") }}
            <span class="font-mono">{{ props.taskSupervision.summary.running }}</span>
          </Badge>
          <Badge
            variant="outline"
            :class="props.taskStateBadgeClass('DEGRADED')"
          >
            {{ $t("dashboard.taskSupervision.summary.degraded") }}
            <span class="font-mono">{{ props.taskSupervision.summary.degraded }}</span>
          </Badge>
          <Badge
            variant="outline"
            :class="props.taskStateBadgeClass('FAILED')"
          >
            {{ $t("dashboard.taskSupervision.summary.failed") }}
            <span class="font-mono">{{ props.taskSupervision.summary.failed }}</span>
          </Badge>
          <Badge
            variant="outline"
            :class="props.taskStateBadgeClass('DISABLED')"
          >
            {{ $t("dashboard.taskSupervision.summary.disabled") }}
            <span class="font-mono">{{ props.taskSupervision.summary.disabled }}</span>
          </Badge>
        </template>
      </template>
    </SectionHeader>

    <div class="px-4 py-4 sm:px-6">
      <div
        v-if="props.loading"
        class="flex items-center justify-center py-12"
      >
        <Loader2 class="mr-2 h-4 w-4 animate-spin text-gray-400" />
        <span class="text-sm text-gray-500">
          {{ $t("dashboard.taskSupervision.loading") }}
        </span>
      </div>
      <div
        v-else-if="props.error"
        class="flex flex-col items-center justify-center rounded-md bg-red-50 px-4 py-10 text-center"
      >
        <AlertCircle class="mb-3 h-8 w-8 stroke-1 text-red-500" />
        <p class="text-sm font-medium text-red-600">
          {{ $t("dashboard.taskSupervision.loadFailed") }}
        </p>
      </div>
      <div
        v-else-if="props.taskSupervision.tasks.length === 0"
        class="rounded-md border border-dashed border-gray-200 bg-gray-50 px-4 py-10 text-center text-sm text-gray-500"
      >
        {{ $t("dashboard.taskSupervision.empty") }}
      </div>
      <template v-else>
        <div class="hidden overflow-hidden md:block">
          <Table scroll container-class="h-auto max-h-[24rem]" class="table-fixed text-sm">
            <TableCaption class="sr-only">
              {{ $t("dashboard.taskSupervision.title") }}
            </TableCaption>
            <TableHeader sticky>
              <TableRow class="text-xs uppercase tracking-wide text-gray-500">
                <TableHead class="w-[22%]">
                  {{ $t("dashboard.taskSupervision.fields.task") }}
                </TableHead>
                <TableHead class="w-[10%]">
                  {{ $t("dashboard.taskSupervision.fields.policy") }}
                </TableHead>
                <TableHead class="w-[10%]">
                  {{ $t("dashboard.taskSupervision.fields.state") }}
                </TableHead>
                <TableHead class="w-[14%]">
                  {{ $t("dashboard.taskSupervision.fields.started") }}
                </TableHead>
                <TableHead class="w-[14%]">
                  {{ $t("dashboard.taskSupervision.fields.lastSuccess") }}
                </TableHead>
                <TableHead class="w-[14%]">
                  {{ $t("dashboard.taskSupervision.fields.lastFailure") }}
                </TableHead>
                <TableHead class="w-[16%]">
                  {{ $t("dashboard.taskSupervision.fields.failureCategory") }}
                </TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              <TableRow
                v-for="task in props.taskSupervision.tasks"
                :key="task.task_id"
                class="align-top"
              >
                <TableCell class="break-words font-mono text-xs font-medium text-gray-900">
                  {{ task.task_id }}
                </TableCell>
                <TableCell>
                  <Badge
                    variant="outline"
                    :class="props.taskPolicyBadgeClass(task.policy)"
                  >
                    {{ props.taskPolicyLabel(task.policy) }}
                  </Badge>
                </TableCell>
                <TableCell>
                  <Badge
                    variant="outline"
                    :class="props.taskStateBadgeClass(task.state)"
                  >
                    {{ props.taskStateLabel(task.state) }}
                  </Badge>
                </TableCell>
                <TableCell class="text-xs text-gray-600">
                  {{ props.formatDateTime(task.started_at) }}
                </TableCell>
                <TableCell class="text-xs text-gray-600">
                  {{ props.formatDateTime(task.last_success_at) }}
                </TableCell>
                <TableCell class="text-xs text-gray-600">
                  {{ props.formatDateTime(task.last_failure_at) }}
                </TableCell>
                <TableCell class="break-words text-xs text-gray-600">
                  {{ props.taskFailureCategoryLabel(task.failure_category) }}
                </TableCell>
              </TableRow>
            </TableBody>
          </Table>
        </div>

        <ul class="divide-y divide-gray-100 md:hidden">
          <li
            v-for="task in props.taskSupervision.tasks"
            :key="`mobile-${task.task_id}`"
            class="py-4 first:pt-0 last:pb-0"
          >
            <p class="break-words font-mono text-sm font-medium text-gray-900">
              <span class="sr-only">
                {{ $t("dashboard.taskSupervision.fields.task") }}:
              </span>
              {{ task.task_id }}
            </p>
            <dl class="mt-3 grid grid-cols-2 gap-x-4 gap-y-3 text-xs">
              <div>
                <dt class="text-gray-400">
                  {{ $t("dashboard.taskSupervision.fields.policy") }}
                </dt>
                <dd class="mt-1">
                  <Badge
                    variant="outline"
                    :class="props.taskPolicyBadgeClass(task.policy)"
                  >
                    {{ props.taskPolicyLabel(task.policy) }}
                  </Badge>
                </dd>
              </div>
              <div>
                <dt class="text-gray-400">
                  {{ $t("dashboard.taskSupervision.fields.state") }}
                </dt>
                <dd class="mt-1">
                  <Badge
                    variant="outline"
                    :class="props.taskStateBadgeClass(task.state)"
                  >
                    {{ props.taskStateLabel(task.state) }}
                  </Badge>
                </dd>
              </div>
              <div>
                <dt class="text-gray-400">
                  {{ $t("dashboard.taskSupervision.fields.started") }}
                </dt>
                <dd class="mt-1 text-gray-700">
                  {{ props.formatDateTime(task.started_at) }}
                </dd>
              </div>
              <div>
                <dt class="text-gray-400">
                  {{ $t("dashboard.taskSupervision.fields.lastSuccess") }}
                </dt>
                <dd class="mt-1 text-gray-700">
                  {{ props.formatDateTime(task.last_success_at) }}
                </dd>
              </div>
              <div>
                <dt class="text-gray-400">
                  {{ $t("dashboard.taskSupervision.fields.lastFailure") }}
                </dt>
                <dd class="mt-1 text-gray-700">
                  {{ props.formatDateTime(task.last_failure_at) }}
                </dd>
              </div>
              <div>
                <dt class="text-gray-400">
                  {{ $t("dashboard.taskSupervision.fields.failureCategory") }}
                </dt>
                <dd class="mt-1 break-words text-gray-700">
                  {{ props.taskFailureCategoryLabel(task.failure_category) }}
                </dd>
              </div>
            </dl>
          </li>
        </ul>
      </template>
    </div>
  </section>
</template>
