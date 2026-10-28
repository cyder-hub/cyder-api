<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { parseDate, type DateValue } from "@internationalized/date";
import { CalendarDays } from "lucide-vue-next";
import { useAppI18n } from "@/i18n";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Calendar } from "@/components/ui/calendar";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { SELF_STATISTICS_TIME_PRESETS, type SelfStatisticsResolvedTime, type SelfStatisticsTimeSelection } from "@/services/types/selfStatistics";
import { personalCustomDates } from "./statisticsQuery";
import { statisticsTimestamp } from "./statisticsPresentation";
import { createPersonalReadBlock } from "../personalRead";
import { currentAccountGeneration, onAccountScopeChange } from "@/services/accountScope";

const props = defineProps<{ time: SelfStatisticsTimeSelection; resolved: SelfStatisticsResolvedTime | null; resolveToday: (signal: AbortSignal) => Promise<SelfStatisticsResolvedTime>; disabled?: boolean }>();
const emit = defineEmits<{ apply: [time: SelfStatisticsTimeSelection] }>();
const { t, locale } = useAppI18n();
const open = ref(false), start = ref(""), end = ref(""), attempted = ref(false);
const revision = ref(0);
const clock = createPersonalReadBlock<SelfStatisticsResolvedTime>({ generation: currentAccountGeneration, blocked: () => !open.value || Boolean(props.disabled) }, () => { revision.value++; });
const clockState = computed(() => { revision.value; return { ...clock.state }; });
const selectionLabel = computed(() => props.time.kind === "CUSTOM" ? `${props.time.start_date} – ${props.time.end_date}` : t(`selfStatistics.presets.${props.time.preset}`));
const serverToday = computed(() => clockState.value.data ? statisticsTimestamp(clockState.value.data.as_of_ms, clockState.value.data.timezone).slice(0, 10) : "");
const valid = computed(() => {
  const value = personalCustomDates(start.value, end.value);
  return clockState.value.status === "success" && value && serverToday.value && end.value <= serverToday.value ? value : null;
});
function readToday() { clock.reset(); return clock.read(signal => props.resolveToday(signal)); }
function close() { open.value = false; clock.reset(); }
function visibilityChanged() { if (document.visibilityState !== "visible") close(); }
const stopScope = onAccountScopeChange(close);
onMounted(() => document.addEventListener("visibilitychange", visibilityChanged));
onBeforeUnmount(() => { close(); stopScope(); document.removeEventListener("visibilitychange", visibilityChanged); });
function date(value: string) { try { return parseDate(value); } catch { return undefined; } }
function openCustom() {
  if (!props.resolved) return;
  start.value = props.time.kind === "CUSTOM" ? props.time.start_date : statisticsTimestamp(props.resolved.current.start_ms, props.resolved.timezone).slice(0, 10);
  end.value = props.time.kind === "CUSTOM" ? props.time.end_date : statisticsTimestamp(Math.max(props.resolved.current.start_ms, props.resolved.current.end_ms - 1), props.resolved.timezone).slice(0, 10);
  attempted.value = false; open.value = true;
  void readToday();
}
function select(value: unknown) {
  if (value === "CUSTOM") openCustom();
  else if (SELF_STATISTICS_TIME_PRESETS.includes(value as typeof SELF_STATISTICS_TIME_PRESETS[number])) emit("apply", { kind: "PRESET", preset: value as typeof SELF_STATISTICS_TIME_PRESETS[number] });
}
function apply() {
  attempted.value = true;
  if (!valid.value) return;
  emit("apply", valid.value); close();
}
function chooseDate(field: "start" | "end", value: DateValue | undefined) {
  if (!value) return;
  if (field === "start") start.value = value.toString(); else end.value = value.toString();
}
</script>

<template>
  <div class="flex min-w-0 items-center gap-2">
    <Select :model-value="time.kind === 'PRESET' ? time.preset : 'CUSTOM'" :disabled="disabled" @update:model-value="select"><SelectTrigger class="w-full" :aria-label="t('selfStatistics.period')" data-self-statistics-period><SelectValue><span :class="time.kind === 'CUSTOM' && 'text-xs tabular-nums'">{{ selectionLabel }}</span></SelectValue></SelectTrigger><SelectContent><SelectItem v-for="preset in SELF_STATISTICS_TIME_PRESETS" :key="preset" :value="preset">{{ t(`selfStatistics.presets.${preset}`) }}</SelectItem><SelectItem value="CUSTOM" :disabled="!resolved">{{ t('selfStatistics.custom') }}</SelectItem></SelectContent></Select>
    <Button v-if="time.kind === 'CUSTOM'" variant="outline" size="icon" :disabled="disabled || !resolved" :aria-label="t('selfStatistics.editDates')" @click="openCustom"><CalendarDays /></Button>
    <Dialog :open="open" @update:open="value => { if (!value) close(); }"><DialogContent class="flex max-h-[90dvh] flex-col sm:max-w-2xl" data-self-custom-range>
      <DialogHeader><DialogTitle>{{ t('selfStatistics.custom') }}</DialogTitle><DialogDescription>{{ t('selfStatistics.customHelp') }}</DialogDescription></DialogHeader>
      <SelfErrorNotice v-if="clockState.status === 'failure'" context="query" :reason="clockState.reason" :title="t('selfStatistics.timeFailed')" retry-read @retry="readToday" />
      <p v-else-if="clockState.status !== 'success'" role="status" class="py-8 text-center text-sm text-gray-500">{{ t('common.loading') }}</p>
      <div v-else class="grid min-h-0 gap-5 overflow-y-auto sm:grid-cols-2">
        <div v-for="field in (['start', 'end'] as const)" :key="field" class="min-w-0"><label :for="`self-${field}-date`" class="text-sm font-medium">{{ t(`selfStatistics.${field}Date`) }}</label>
          <Input :id="`self-${field}-date`" class="mt-2" :model-value="field === 'start' ? start : end" placeholder="YYYY-MM-DD" inputmode="numeric" maxlength="10" :aria-invalid="attempted && !valid" @update:model-value="field === 'start' ? start = String($event) : end = String($event)" />
          <Calendar :model-value="date(field === 'start' ? start : end)" :default-placeholder="date(serverToday)" :min-value="parseDate('1970-01-01')" :max-value="date(serverToday)" :locale="locale" layout="month-and-year" class="mx-auto" @update:model-value="chooseDate(field, $event as DateValue | undefined)" />
        </div>
      </div>
      <p v-if="attempted && !valid" role="alert" class="text-xs text-destructive">{{ t('selfStatistics.invalidDates') }}</p>
      <DialogFooter class="items-center gap-2 border-t pt-4"><span class="mr-auto text-xs text-gray-500">{{ clockState.data?.timezone ?? resolved?.timezone }}</span><Button variant="ghost" @click="close">{{ t('common.cancel') }}</Button><Button :disabled="disabled || clockState.status !== 'success'" data-self-apply-dates @click="apply">{{ t('selfStatistics.apply') }}</Button></DialogFooter>
    </DialogContent></Dialog>
  </div>
</template>
