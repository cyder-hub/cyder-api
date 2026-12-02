<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { parseDate, today, getLocalTimeZone, type DateValue } from "@internationalized/date";
import { CalendarDays, Plus, Trash2, X } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Calendar } from "@/components/ui/calendar";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import {
  formatDateLabel, nextRuleKey, toSchedulePayload,
  toggleExcludedDate, toggleIncludedDate, validCalendarDate, validateScheduleDraft,
  type EditableRule, type ScheduleDraft, type ScheduleIssue, type SchedulePayload,
} from "../composables/scheduleEditor";

export interface SchedulePreview {
  schedule_id: number | null;
  version_id: number | null;
  local_datetime: string;
  timezone: string;
  matched: boolean;
  reason: "EXCLUDED_DATE" | "INCLUDED_DATE" | "BASE_RULE" | "NO_MATCH";
  rule_keys: string[];
}

const props = defineProps<{
  disabled?: boolean;
  metadataReadonly?: boolean;
  preview?: SchedulePreview | null;
  previewLoading?: boolean;
  previewError?: string | null;
}>();
const emit = defineEmits<{ "preview-requested": [pricingAt: number] }>();
const draft = defineModel<ScheduleDraft>({ required: true });
const { t, locale } = useI18n();
const showErrors = ref(false);
const focusPath = ref("");
const pickerError = ref<"conflictingDate" | "missingRule" | null>(null);
const excludeOpen = ref(false);
const includeOpen = ref(false);
const selectedRuleKey = ref("");
const previewAt = ref("");
const previewInputError = ref(false);
const browserZone = Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
const timezones = computed(() => [...new Set([draft.value.timezone, "UTC", ...((Intl as typeof Intl & { supportedValuesOf?: (key: "timeZone") => string[] }).supportedValuesOf?.("timeZone") ?? [])])].filter(Boolean));
const issues = computed(() => validateScheduleDraft(draft.value));
const includeRuleKey = computed(() => draft.value.rules.length === 1 ? draft.value.rules[0]!.rule_key : selectedRuleKey.value);
const includeDatesForRule = computed(() => draft.value.include_dates.filter((entry) => entry.rule_key === includeRuleKey.value && validCalendarDate(entry.date)).map((entry) => parseDate(entry.date)));
const excludeDates = computed(() => draft.value.exclude_dates.filter(validCalendarDate).map((date) => parseDate(date)));
const initialPlaceholder = today(getLocalTimeZone());
const sortedIncludes = computed(() => [...draft.value.include_dates].sort((a, b) => a.date.localeCompare(b.date)));
const sortedExcludes = computed(() => [...draft.value.exclude_dates].sort());

function issueAt(path: string): ScheduleIssue | undefined {
  return showErrors.value ? issues.value.find((issue) => issue.path === path) : undefined;
}
function issueText(path: string): string {
  const issue = issueAt(path);
  return issue ? t(`pricingScheduleEditor.errors.${issue.code}`) : "";
}
function calendarDate(value: DateValue): string { return value.toString(); }
function updateExcluded(values: DateValue[] | DateValue | undefined): void {
  if (!Array.isArray(values)) return;
  const next = new Set(values.map(calendarDate));
  const previous = new Set(draft.value.exclude_dates);
  const changed = [...next].find((date) => !previous.has(date)) ?? [...previous].find((date) => !next.has(date));
  if (changed) toggleExcludedDate(draft.value, changed);
  pickerError.value = null;
}
function updateIncluded(values: DateValue[] | DateValue | undefined): void {
  if (!Array.isArray(values)) return;
  const ruleKey = includeRuleKey.value;
  if (!ruleKey || !draft.value.rules.some((rule) => rule.rule_key === ruleKey)) { pickerError.value = "missingRule"; return; }
  const next = new Set(values.map(calendarDate));
  const previous = new Set(draft.value.include_dates.filter((entry) => entry.rule_key === ruleKey).map((entry) => entry.date));
  const changed = [...next].find((date) => !previous.has(date)) ?? [...previous].find((date) => !next.has(date));
  if (changed) pickerError.value = toggleIncludedDate(draft.value, changed, ruleKey) === "conflict" ? "conflictingDate" : null;
}
function addRule(): void {
  if (draft.value.rules.length >= 64) return;
  const rule: EditableRule = { rule_key: nextRuleKey(draft.value.rules), name: "", day_kind: "EVERY_DAY", intervals: [{ start: "09:00", end: "17:00" }] };
  draft.value.rules.push(rule);
}
function addInterval(rule: EditableRule): void {
  if (draft.value.rules.reduce((count, item) => count + item.intervals.length, 0) < 64) rule.intervals.push({ start: "09:00", end: "17:00" });
}
function removeInclude(date: string): void { const index = draft.value.include_dates.findIndex((entry) => entry.date === date); if (index >= 0) draft.value.include_dates.splice(index, 1); }
function removeExclude(date: string): void { toggleExcludedDate(draft.value, date); }
function setIncludeRule(date: string, value: unknown): void {
  const item = draft.value.include_dates.find((entry) => entry.date === date);
  if (item) item.rule_key = String(value);
}
function validate(): boolean {
  showErrors.value = true;
  focusPath.value = issues.value[0]?.path ?? "";
  if (focusPath.value) document.querySelector<HTMLElement>(`[data-schedule-field="${focusPath.value}"]`)?.focus();
  return issues.value.length === 0;
}
function payload(): SchedulePayload | null { return validate() ? toSchedulePayload(draft.value) : null; }
function requestPreview(): void {
  if (!validate()) return;
  const timestamp = Date.parse(previewAt.value);
  previewInputError.value = !Number.isFinite(timestamp);
  if (!previewInputError.value) emit("preview-requested", timestamp);
}
defineExpose({ validate, payload });
</script>

<template>
  <div data-schedule-editor class="space-y-6">
    <section class="border-b border-gray-100 pb-5">
      <h2 class="text-base font-semibold text-gray-900">{{ t("pricingScheduleEditor.details") }}</h2>
      <div class="mt-4 grid gap-4 sm:grid-cols-2">
        <div>
          <Label for="schedule-name">{{ t("pricingScheduleEditor.name") }}</Label>
          <Input id="schedule-name" v-model="draft.name" data-schedule-field="name" class="mt-1.5" :disabled="disabled || metadataReadonly" :aria-invalid="!!issueAt('name')" />
          <p v-if="issueAt('name')" role="alert" class="mt-1 text-xs text-red-700">{{ issueText("name") }}</p>
        </div>
        <div>
          <Label for="schedule-timezone">{{ t("pricingScheduleEditor.timezone") }}</Label>
          <Select v-model="draft.timezone" :disabled="disabled">
            <SelectTrigger id="schedule-timezone" data-schedule-field="timezone" class="mt-1.5 w-full" :aria-invalid="!!issueAt('timezone')"><SelectValue /></SelectTrigger>
            <SelectContent><SelectItem v-for="zone in timezones" :key="zone" :value="zone">{{ zone }}</SelectItem></SelectContent>
          </Select>
          <p v-if="issueAt('timezone')" role="alert" class="mt-1 text-xs text-red-700">{{ issueText("timezone") }}</p>
        </div>
        <div class="sm:col-span-2">
          <Label for="schedule-description">{{ t("pricingScheduleEditor.description") }}</Label>
          <Textarea id="schedule-description" v-model="draft.description" data-schedule-field="description" class="mt-1.5" :disabled="disabled || metadataReadonly" :aria-invalid="!!issueAt('description')" />
          <p v-if="issueAt('description')" role="alert" class="mt-1 text-xs text-red-700">{{ issueText("description") }}</p>
        </div>
      </div>
    </section>

    <section class="border-b border-gray-100 pb-5">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div><h2 class="text-base font-semibold text-gray-900">{{ t("pricingScheduleEditor.rules") }}</h2><HelpHint :label="$t('common.details')" :content="t('pricingScheduleEditor.rulesHelp')" /></div>
        <Button variant="outline" :disabled="disabled || draft.rules.length >= 64" @click="addRule"><Plus class="size-4" />{{ t("pricingScheduleEditor.addRule") }}</Button>
      </div>
      <p v-if="issueAt('rules')" role="alert" class="mt-2 text-sm text-red-700">{{ issueText("rules") }}</p>
      <div class="mt-4 space-y-4">
        <div v-for="(rule, ruleIndex) in draft.rules" :key="ruleIndex" :data-rule-key="rule.rule_key" class="rounded-lg border border-gray-200 p-3 sm:p-4">
          <div class="grid gap-3 sm:grid-cols-2 lg:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_minmax(0,1fr)_auto]">
            <div><Label :for="`rule-name-${ruleIndex}`">{{ t("pricingScheduleEditor.ruleName") }}</Label><Input :id="`rule-name-${ruleIndex}`" v-model="rule.name" :data-schedule-field="`rules.${ruleIndex}.name`" class="mt-1.5" :disabled="disabled" /><p v-if="issueAt(`rules.${ruleIndex}.name`)" role="alert" class="mt-1 text-xs text-red-700">{{ issueText(`rules.${ruleIndex}.name`) }}</p></div>
            <div><Label :for="`rule-key-${ruleIndex}`">{{ t("pricingScheduleEditor.ruleKey") }}</Label><Input :id="`rule-key-${ruleIndex}`" v-model="rule.rule_key" :data-schedule-field="`rules.${ruleIndex}.rule_key`" class="mt-1.5 font-mono" :disabled="disabled" /><p v-if="issueAt(`rules.${ruleIndex}.rule_key`)" role="alert" class="mt-1 text-xs text-red-700">{{ issueText(`rules.${ruleIndex}.rule_key`) }}</p></div>
            <div><Label :for="`rule-kind-${ruleIndex}`">{{ t("pricingScheduleEditor.dayKind") }}</Label><Select v-model="rule.day_kind" :disabled="disabled"><SelectTrigger :id="`rule-kind-${ruleIndex}`" class="mt-1.5 w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="EVERY_DAY">{{ t("pricingScheduleEditor.everyDay") }}</SelectItem><SelectItem value="MONDAY_TO_FRIDAY">{{ t("pricingScheduleEditor.weekdays") }}</SelectItem><SelectItem value="SATURDAY_AND_SUNDAY">{{ t("pricingScheduleEditor.weekends") }}</SelectItem></SelectContent></Select></div>
            <Button variant="ghost" size="icon" class="mt-5" :disabled="disabled" :aria-label="t('pricingScheduleEditor.removeRule', { name: rule.name || rule.rule_key })" @click="draft.rules.splice(ruleIndex, 1)"><Trash2 class="size-4" /></Button>
          </div>
          <div class="mt-4 space-y-2">
            <Label>{{ t("pricingScheduleEditor.intervals") }}</Label>
            <div v-for="(interval, intervalIndex) in rule.intervals" :key="intervalIndex" class="flex flex-wrap items-center gap-2">
              <Input v-model="interval.start" :aria-label="t('pricingScheduleEditor.start')" :data-schedule-field="`rules.${ruleIndex}.intervals.${intervalIndex}`" inputmode="numeric" placeholder="09:00" class="w-28" :disabled="disabled" />
              <span class="text-sm text-gray-500">–</span>
              <Input v-model="interval.end" :aria-label="t('pricingScheduleEditor.end')" inputmode="numeric" placeholder="24:00" class="w-28" :disabled="disabled" />
              <Button variant="ghost" size="icon-sm" :disabled="disabled" :aria-label="t('pricingScheduleEditor.removeInterval')" @click="rule.intervals.splice(intervalIndex, 1)"><X class="size-4" /></Button>
              <p v-if="issueAt(`rules.${ruleIndex}.intervals.${intervalIndex}`)" role="alert" class="basis-full text-xs text-red-700">{{ issueText(`rules.${ruleIndex}.intervals.${intervalIndex}`) }}</p>
            </div>
            <p v-if="issueAt(`rules.${ruleIndex}.intervals`)" role="alert" class="text-xs text-red-700">{{ issueText(`rules.${ruleIndex}.intervals`) }}</p>
            <Button variant="outline" size="sm" :disabled="disabled" @click="addInterval(rule)"><Plus class="size-4" />{{ t("pricingScheduleEditor.addInterval") }}</Button>
            <HelpHint :label="$t('common.details')" :content="t('pricingScheduleEditor.intervalHelp')" />
          </div>
        </div>
      </div>
    </section>

    <section class="grid gap-4 lg:grid-cols-2">
      <div class="min-w-0 border-b border-gray-100 pb-5">
        <h2 class="text-base font-semibold text-gray-900">{{ t("pricingScheduleEditor.excludeDates") }}</h2>
        <HelpHint :label="$t('common.details')" :content="t('pricingScheduleEditor.excludeHelp')" />
        <Popover v-model:open="excludeOpen"><PopoverTrigger as-child><Button class="mt-3" variant="outline" :disabled="disabled"><CalendarDays class="size-4" />{{ t("pricingScheduleEditor.pickDates") }}</Button></PopoverTrigger><PopoverContent class="w-auto max-w-[calc(100vw-1rem)] max-h-(--reka-popover-content-available-height) overflow-auto p-0" align="start" prioritize-position sticky="always" :collision-padding="8"><div class="p-2"><Calendar :model-value="excludeDates" multiple layout="month-and-year" :default-placeholder="initialPlaceholder" :locale="locale" @update:model-value="updateExcluded" /></div><div class="border-t p-2 text-right"><Button size="sm" @click="excludeOpen = false">{{ t("pricingScheduleEditor.done") }}</Button></div></PopoverContent></Popover>
        <div class="mt-3 flex flex-wrap gap-2"><div v-for="(date, index) in sortedExcludes" :key="date" class="inline-flex min-h-9 items-center gap-1 rounded-md border border-gray-200 bg-gray-50 px-2 text-sm"><span>{{ formatDateLabel(date, locale) }}</span><Button variant="ghost" size="icon-sm" :disabled="disabled" :aria-label="t('pricingScheduleEditor.removeDate', { date })" @click="removeExclude(date)"><X class="size-3.5" /></Button><span v-if="issueAt(`exclude_dates.${index}`)" role="alert" class="text-red-700">{{ issueText(`exclude_dates.${index}`) }}</span></div></div>
      </div>
      <div class="min-w-0 border-b border-gray-100 pb-5">
        <h2 class="text-base font-semibold text-gray-900">{{ t("pricingScheduleEditor.includeDates") }}</h2>
        <HelpHint :label="$t('common.details')" :content="t('pricingScheduleEditor.includeHelp')" />
        <div v-if="draft.rules.length > 1" class="mt-3 max-w-sm"><Label for="include-rule">{{ t("pricingScheduleEditor.includeRule") }}</Label><Select v-model="selectedRuleKey" :disabled="disabled"><SelectTrigger id="include-rule" class="mt-1.5 w-full"><SelectValue :placeholder="t('pricingScheduleEditor.chooseRule')" /></SelectTrigger><SelectContent><SelectItem v-for="rule in draft.rules" :key="rule.rule_key" :value="rule.rule_key">{{ rule.name || rule.rule_key }}</SelectItem></SelectContent></Select></div>
        <Popover v-model:open="includeOpen"><PopoverTrigger as-child><Button class="mt-3" variant="outline" :disabled="disabled || !includeRuleKey"><CalendarDays class="size-4" />{{ t("pricingScheduleEditor.pickDates") }}</Button></PopoverTrigger><PopoverContent class="w-auto max-w-[calc(100vw-1rem)] max-h-(--reka-popover-content-available-height) overflow-auto p-0" align="start" prioritize-position sticky="always" :collision-padding="8"><div class="p-2"><Calendar :model-value="includeDatesForRule" multiple layout="month-and-year" :default-placeholder="initialPlaceholder" :locale="locale" @update:model-value="updateIncluded" /></div><p v-if="pickerError" role="alert" class="px-3 pb-2 text-xs text-red-700">{{ t(`pricingScheduleEditor.errors.${pickerError}`) }}</p><div class="border-t p-2 text-right"><Button size="sm" @click="includeOpen = false">{{ t("pricingScheduleEditor.done") }}</Button></div></PopoverContent></Popover>
        <div class="mt-3 space-y-2"><div v-for="(entry, index) in sortedIncludes" :key="entry.date" class="flex flex-wrap items-center gap-2 rounded-md border border-gray-200 bg-gray-50 p-2 text-sm"><span>{{ formatDateLabel(entry.date, locale) }}</span><Select :model-value="entry.rule_key" :disabled="disabled" @update:model-value="setIncludeRule(entry.date, $event)"><SelectTrigger :data-schedule-field="`include_dates.${index}`" class="min-w-32 max-w-full flex-1 bg-white"><SelectValue :placeholder="t('pricingScheduleEditor.chooseRule')" /></SelectTrigger><SelectContent><SelectItem v-for="rule in draft.rules" :key="rule.rule_key" :value="rule.rule_key">{{ rule.name || rule.rule_key }}</SelectItem></SelectContent></Select><Button variant="ghost" size="icon-sm" :disabled="disabled" :aria-label="t('pricingScheduleEditor.removeDate', { date: entry.date })" @click="removeInclude(entry.date)"><X class="size-4" /></Button><p v-if="draft.exclude_dates.includes(entry.date)" class="basis-full text-xs text-amber-700">{{ t("pricingScheduleEditor.exclusionWins") }}</p><p v-if="issueAt(`include_dates.${index}`)" role="alert" class="basis-full text-xs text-red-700">{{ issueText(`include_dates.${index}`) }}</p></div></div>
      </div>
    </section>
    <p v-if="issueAt('dates')" role="alert" class="text-sm text-red-700">{{ issueText("dates") }}</p>

    <section class="border-b border-gray-100 pb-5">
      <h2 class="text-base font-semibold text-gray-900">{{ t("pricingScheduleEditor.preview") }}</h2>
      <HelpHint :label="$t('common.details')" :content="t('pricingScheduleEditor.previewHelp')" />
      <div class="mt-3 flex flex-wrap items-end gap-2"><div class="min-w-56 flex-1 sm:max-w-xs"><Label for="schedule-preview-at">{{ t("pricingScheduleEditor.previewAt") }} ({{ browserZone }})</Label><Input id="schedule-preview-at" v-model="previewAt" type="datetime-local" class="mt-1.5" :disabled="disabled" /></div><Button :disabled="disabled || previewLoading" @click="requestPreview">{{ t("pricingScheduleEditor.runPreview") }}</Button></div>
      <p v-if="previewInputError" role="alert" class="mt-2 text-xs text-red-700">{{ t("pricingScheduleEditor.errors.previewAt") }}</p>
      <p v-if="previewError" role="alert" class="mt-2 text-sm text-red-700">{{ previewError }}</p>
      <div v-if="preview" data-schedule-preview class="mt-3 rounded-md bg-gray-50 p-3 text-sm text-gray-700"><p>{{ preview.local_datetime }} · {{ preview.timezone }}</p><p class="mt-1 font-medium">{{ t(`pricingScheduleEditor.previewReasons.${preview.reason}`) }} · {{ preview.matched ? t("pricingScheduleEditor.matched") : t("pricingScheduleEditor.notMatched") }}</p><p class="mt-1">{{ t("pricingScheduleEditor.version") }}: {{ preview.version_id ?? t("pricingScheduleEditor.draftVersion") }} · {{ preview.rule_keys.join(", ") || "—" }}</p></div>
    </section>
  </div>
</template>
