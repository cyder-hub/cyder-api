<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";

import { Badge } from "@/components/ui/badge";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import type {
  DaySelector,
  PriceProfile,
  RateCardVersionDetail,
  ScheduleWindow,
  UsageMeter,
} from "@/services/types";
import { usageMeterLabel } from "@/utils/usageMeter";
import { formatPicoAmount } from "../composables/rateCardNumbers";

const props = defineProps<{ version: RateCardVersionDetail; currency: string }>();
const { t, locale } = useI18n();

const profiles = computed(() => props.version.pricing.standard
  ? [{
      key: "standard",
      label: t("rateCardEditPage.editor.standard"),
      profile: props.version.pricing.standard,
    }]
  : [
      {
        key: "default",
        label: t("rateCardEditPage.timeline.defaultPeriod"),
        profile: props.version.pricing.scheduled!.default_profile,
      },
      {
        key: "alternate",
        label: t("rateCardEditPage.timeline.alternatePeriod"),
        profile: props.version.pricing.scheduled!.alternate_profile,
      },
    ]);

const schedule = computed(() => props.version.pricing.scheduled);
const meters = (profile: PriceProfile) => profile.base.items.map((entry) => entry.meter);
const item = (profile: PriceProfile, meter: UsageMeter, band: number) =>
  (band === 0 ? profile.base : profile.tiers[band - 1])
    ?.items.find((candidate) => candidate.meter === meter);

function meterLabel(meter: UsageMeter): string {
  return usageMeterLabel(meter, t);
}

function triggerLabel(trigger: "UPSTREAM_SUCCESS" | "UPSTREAM_DISPATCHED" | null): string {
  if (trigger === null) return "—";
  return t(trigger === "UPSTREAM_DISPATCHED"
    ? "rateCardEditPage.editor.triggerDispatched"
    : "rateCardEditPage.editor.triggerSuccess");
}

function quantityLabel(value: number): string {
  return new Intl.NumberFormat(locale.value, { maximumFractionDigits: 0 }).format(value);
}

function minuteLabel(value: number): string {
  if (value === 1_440) return "24:00";
  return `${String(Math.floor(value / 60)).padStart(2, "0")}:${String(value % 60).padStart(2, "0")}`;
}

function weekdayLabel(day: number): string {
  return new Intl.DateTimeFormat(locale.value, { weekday: "short", timeZone: "UTC" })
    .format(new Date(Date.UTC(2024, 0, day)));
}

function selectorLabel(selector: DaySelector): string {
  if (selector.kind === "EVERY_DAY") return t("rateCardEditPage.editor.everyDay");
  if (selector.kind === "WEEKDAYS") return t("rateCardEditPage.editor.weekdays");
  if (selector.kind === "WEEKENDS") return t("rateCardEditPage.editor.weekends");
  return new Intl.ListFormat(locale.value, { style: "short", type: "conjunction" })
    .format(selector.weekdays.map(weekdayLabel));
}

function windowLabel(window: ScheduleWindow): string {
  return `${selectorLabel(window.day_selector)} ${minuteLabel(window.start_minute)}–${minuteLabel(window.end_minute)}`;
}
</script>

<template>
  <div class="flex min-w-0 flex-col gap-4">
    <Tabs :key="version.id" :default-value="profiles[0]!.key" class="min-w-0">
      <div class="flex min-h-7 items-start justify-between gap-3">
        <Badge variant="outline" class="font-mono">{{ currency }}</Badge>
        <TabsList v-if="profiles.length > 1" class="h-7 p-0.5">
          <TabsTrigger v-for="entry in profiles" :key="entry.key" :value="entry.key" class="h-6 px-2 text-[11px]">
            {{ entry.label }}
          </TabsTrigger>
        </TabsList>
      </div>

      <TabsContent
        v-for="entry in profiles"
        :key="entry.key"
        :value="entry.key"
        class="mt-3 min-w-0"
      >
        <Table scroll container-class="h-auto max-h-[28rem]" class="min-w-[36rem] text-xs">
          <TableHeader sticky>
            <TableRow class="hover:bg-transparent">
              <TableHead>{{ t("rateCardEditPage.editor.meter") }}</TableHead>
              <TableHead>{{ t("rateCardEditPage.editor.base") }}</TableHead>
              <TableHead v-for="(tier, index) in entry.profile.tiers" :key="index">
                <span class="block">{{ t("rateCardEditPage.editor.tier", { number: index + 1 }) }}</span>
                <span class="font-normal text-muted-foreground">
                  {{ t("rateCardEditPage.timeline.tierMinimum", { count: quantityLabel(tier.min_total_input_tokens) }) }}
                </span>
              </TableHead>
              <TableHead>{{ t("rateCardEditPage.editor.trigger") }}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow v-for="meter in meters(entry.profile)" :key="meter">
              <TableCell class="font-medium">{{ meterLabel(meter) }}</TableCell>
              <TableCell
                v-for="band in entry.profile.tiers.length + 1"
                :key="band"
                class="font-mono tabular-nums"
              >
                <template v-if="item(entry.profile, meter, band - 1)">
                  <span class="font-medium">
                    {{ formatPicoAmount(item(entry.profile, meter, band - 1)!.amount_picos) }}
                  </span>
                </template>
                <span v-else>—</span>
              </TableCell>
              <TableCell class="text-muted-foreground">
                {{ triggerLabel(item(entry.profile, meter, 0)?.charge_trigger ?? null) }}
              </TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </TabsContent>
    </Tabs>

    <div v-if="schedule" class="flex flex-wrap items-center gap-x-3 gap-y-1 border-t border-border pt-3 text-xs text-muted-foreground">
      <span class="font-mono text-foreground">{{ schedule.timezone }}</span>
      <span v-for="(window, index) in schedule.windows" :key="index">
        {{ windowLabel(window) }}
      </span>
    </div>
  </div>
</template>
