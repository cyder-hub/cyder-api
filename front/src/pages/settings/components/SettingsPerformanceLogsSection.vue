<script setup lang="ts">
import { computed,onMounted,onBeforeUnmount,ref } from "vue";
import { useAppI18n } from "@/i18n";
import { Loader2,Download,RefreshCw,Info } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select,SelectTrigger,SelectValue,SelectContent,SelectGroup,SelectItem } from "@/components/ui/select";
import { Popover,PopoverTrigger,PopoverContent } from "@/components/ui/popover";
import { getPerformanceLogsStatus,downloadPerformanceLogs } from "@/services/performanceLogs";
import { createPerformanceLogsState,type PerformancePreset } from "@/services/performanceLogsState";
import { currentAccountSubject,currentAccountGeneration,onAccountScopeChange } from "@/services/accountScope";
import { saveBrowserBlob } from "@/pages/record/payload-analysis/output";

const {t,locale}=useAppI18n();const revision=ref(0);
const controller=createPerformanceLogsState({subject:currentAccountSubject,generation:currentAccountGeneration,now:Date.now,
  status:getPerformanceLogsStatus,download:downloadPerformanceLogs,save:(blob,filename)=>saveBrowserBlob({blob,filename})},()=>revision.value++);
const state=computed(()=>{revision.value;return {...controller.state};});
const status=computed(()=>state.value.status);
const busy=computed(()=>{revision.value;return controller.busy();});
const presets:PerformancePreset[]=["DAY","WEEK","MONTH","CUSTOM"];
const discarded=computed(()=> {const losses=status.value?.collector.losses;return losses?losses.queue_full+losses.byte_limit+losses.invalid_event+losses.after_close:0;});
const unconfirmed=computed(()=> {const losses=status.value?.collector.losses;return losses?losses.io_unconfirmed+losses.shutdown_unconfirmed:0;});
const timestamp=(value:number)=>new Intl.DateTimeFormat(locale.value,{timeZone:"UTC",dateStyle:"short",timeStyle:"medium"}).format(new Date(value));
const bytes=(value:number)=>`${(value/(1024*1024)).toFixed(1)} MiB`;
const clear=onAccountScopeChange(controller.clear);
onMounted(()=>{void controller.load();});onBeforeUnmount(()=>{clear();controller.clear();});
</script>

<template>
  <section id="performance-logs" class="flex flex-col gap-4 border-t border-border pt-6" data-performance-logs>
    <div class="flex flex-wrap items-center justify-between gap-3">
      <h2 class="text-base font-semibold">{{t('performanceLogs.title')}}</h2>
      <div class="flex items-center gap-2">
        <Popover><PopoverTrigger as-child><Button variant="ghost" size="icon-sm" :aria-label="t('performanceLogs.help')"><Info /></Button></PopoverTrigger><PopoverContent class="w-80 text-sm text-muted-foreground">{{t('performanceLogs.helpText')}}</PopoverContent></Popover>
        <Button variant="outline" size="sm" :disabled="state.loading" @click="controller.load"><Loader2 v-if="state.loading" class="animate-spin" /><RefreshCw v-else />{{t('common.refresh')}}</Button>
      </div>
    </div>
    <p v-if="state.loadError" role="alert" class="text-sm text-destructive">{{t(`performanceLogs.errors.${state.loadError}`)}}</p>
    <p v-if="state.loading&&!status" role="status" class="text-sm text-muted-foreground">{{t('common.loading')}}</p>
    <template v-if="status">
      <div class="flex flex-wrap items-center gap-3 text-sm"><Badge variant="outline">{{t(`performanceLogs.collector.${status.collector.state}`)}}</Badge><span class="text-muted-foreground">{{t('performanceLogs.retained',{files:status.files,size:bytes(status.disk_bytes)})}}</span></div>
      <p v-if="status.files===0" class="text-sm text-muted-foreground">{{t('performanceLogs.noFiles')}}</p>
      <dl class="grid gap-3 text-sm sm:grid-cols-2">
        <div><dt class="text-muted-foreground">{{t('performanceLogs.discarded')}}</dt><dd class="mt-1 tabular-nums">{{discarded}}</dd></div>
        <div><dt class="text-muted-foreground">{{t('performanceLogs.unconfirmed')}}</dt><dd class="mt-1 tabular-nums">{{unconfirmed}}</dd></div>
      </dl>
      <p v-if="status.available_file_time_range.from_ms!==null&&status.available_file_time_range.to_ms!==null" class="text-xs text-muted-foreground">{{t('performanceLogs.fileRange',{from:timestamp(status.available_file_time_range.from_ms),to:timestamp(status.available_file_time_range.to_ms)})}}</p>
    </template>
    <div class="grid items-end gap-3 sm:grid-cols-[minmax(0,1fr)_auto]">
      <div class="flex flex-col gap-2"><Label for="performance-log-range">{{t('performanceLogs.range')}}</Label><Select :model-value="state.preset" :disabled="busy" @update:model-value="value=>controller.setPreset(value as PerformancePreset)"><SelectTrigger id="performance-log-range" class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectGroup><SelectItem v-for="preset in presets" :key="preset" :value="preset">{{t(`performanceLogs.presets.${preset}`)}}</SelectItem></SelectGroup></SelectContent></Select></div>
      <Button variant="outline" :disabled="busy||status?.export_active" @click="controller.download"><Loader2 v-if="busy" class="animate-spin" /><Download v-else />{{state.phase==='PREPARING'?t('performanceLogs.phases.PREPARING'):state.phase==='DOWNLOADING'?t('performanceLogs.phases.DOWNLOADING'):t('performanceLogs.download')}}</Button>
    </div>
    <div v-if="state.preset==='CUSTOM'" class="grid gap-3 sm:grid-cols-2">
      <div class="flex flex-col gap-2"><Label for="performance-log-from">{{t('performanceLogs.from')}}</Label><Input id="performance-log-from" :model-value="state.from" type="datetime-local" :disabled="busy" @update:model-value="value=>controller.setFrom(String(value))" /></div>
      <div class="flex flex-col gap-2"><Label for="performance-log-to">{{t('performanceLogs.to')}}</Label><Input id="performance-log-to" :model-value="state.to" type="datetime-local" :disabled="busy" @update:model-value="value=>controller.setTo(String(value))" /></div>
    </div>
    <p v-if="state.error" role="alert" class="text-sm text-destructive">{{t(`performanceLogs.errors.${state.error}`)}}</p>
    <p v-else-if="state.phase==='SUCCESS'" role="status" class="text-sm text-muted-foreground">{{t('performanceLogs.saved')}}</p>
  </section>
</template>
