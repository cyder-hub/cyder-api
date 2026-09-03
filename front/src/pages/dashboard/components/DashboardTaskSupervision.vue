<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { AlertCircle, Loader2 } from "lucide-vue-next";

import SectionHeader from "@/components/SectionHeader.vue";
import { Badge } from "@/components/ui/badge";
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
        <div class="hidden overflow-x-auto md:block">
          <table class="w-full table-fixed border-collapse text-left text-sm">
            <caption class="sr-only">
              {{ $t("dashboard.taskSupervision.title") }}
            </caption>
            <thead>
              <tr class="border-b border-gray-200 text-xs uppercase tracking-wide text-gray-500">
                <th scope="col" class="w-[22%] px-2 py-2 font-medium">
                  {{ $t("dashboard.taskSupervision.fields.task") }}
                </th>
                <th scope="col" class="w-[10%] px-2 py-2 font-medium">
                  {{ $t("dashboard.taskSupervision.fields.policy") }}
                </th>
                <th scope="col" class="w-[10%] px-2 py-2 font-medium">
                  {{ $t("dashboard.taskSupervision.fields.state") }}
                </th>
                <th scope="col" class="w-[14%] px-2 py-2 font-medium">
                  {{ $t("dashboard.taskSupervision.fields.started") }}
                </th>
                <th scope="col" class="w-[14%] px-2 py-2 font-medium">
                  {{ $t("dashboard.taskSupervision.fields.lastSuccess") }}
                </th>
                <th scope="col" class="w-[14%] px-2 py-2 font-medium">
                  {{ $t("dashboard.taskSupervision.fields.lastFailure") }}
                </th>
                <th scope="col" class="w-[16%] px-2 py-2 font-medium">
                  {{ $t("dashboard.taskSupervision.fields.failureCategory") }}
                </th>
              </tr>
            </thead>
            <tbody class="divide-y divide-gray-100">
              <tr
                v-for="task in props.taskSupervision.tasks"
                :key="task.task_id"
                class="align-top"
              >
                <td class="break-words px-2 py-3 font-mono text-xs font-medium text-gray-900">
                  {{ task.task_id }}
                </td>
                <td class="px-2 py-3">
                  <Badge
                    variant="outline"
                    :class="props.taskPolicyBadgeClass(task.policy)"
                  >
                    {{ props.taskPolicyLabel(task.policy) }}
                  </Badge>
                </td>
                <td class="px-2 py-3">
                  <Badge
                    variant="outline"
                    :class="props.taskStateBadgeClass(task.state)"
                  >
                    {{ props.taskStateLabel(task.state) }}
                  </Badge>
                </td>
                <td class="px-2 py-3 text-xs text-gray-600">
                  {{ props.formatDateTime(task.started_at) }}
                </td>
                <td class="px-2 py-3 text-xs text-gray-600">
                  {{ props.formatDateTime(task.last_success_at) }}
                </td>
                <td class="px-2 py-3 text-xs text-gray-600">
                  {{ props.formatDateTime(task.last_failure_at) }}
                </td>
                <td class="break-words px-2 py-3 text-xs text-gray-600">
                  {{ props.taskFailureCategoryLabel(task.failure_category) }}
                </td>
              </tr>
            </tbody>
          </table>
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
