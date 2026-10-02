<script setup lang="ts">
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { useAppI18n } from "@/i18n";
import { currentAccountGeneration, accountVerificationState, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { getSelfModelConnection } from "@/services/selfConnection";
import { toastController } from "@/services/uiFeedback";
import { copyText } from "@/utils/clipboard";
import { formatTimestamp } from "@/utils/datetime";
import { createConnectionGuideState, connectionCellKey, type ConnectionNameOption } from "./connectionGuideState";

const emit = defineEmits<{ stale: [] }>();
const { t, locale } = useAppI18n();
const revision = ref(0);
const verification = ref(accountVerificationState());
const controller = createConnectionGuideState({ fetch: getSelfModelConnection, generation: currentAccountGeneration,
  blocked: () => verification.value.pending || verification.value.failed || document.visibilityState !== "visible",
  origin: () => window.location.origin, copy: copyText }, () => { revision.value++; });
const state = computed(() => { revision.value; return { ...controller.state }; });
const cell = computed(() => { state.value; return controller.cell(); });
const example = computed(() => { state.value; return controller.example(); });
const shape = computed(() => cell.value?.shapes.find((value) => value.kind === state.value.shape));
let timer: number | null = null;
function stopTimer(): void { if (timer !== null) { window.clearInterval(timer); timer = null; } }
function close(): void { stopTimer(); controller.close(); }
async function open(names: ConnectionNameOption[], name: string): Promise<void> {
  stopTimer(); await controller.open(names, name);
  if (controller.state.open && document.visibilityState === "visible" && timer === null) timer = window.setInterval(() => { void poll(); }, 60_000);
}
function conditionsChanged(): boolean { return controller.state.error === "changed" || controller.state.error === "unavailable"; }
async function poll(): Promise<void> {
  if (!controller.state.open || conditionsChanged()) return;
  await controller.poll();
  if (conditionsChanged()) emit("stale");
}
async function retry(): Promise<void> { await controller.load(); if (controller.state.error === "unavailable") emit("stale"); }
async function copy(field: "code" | "install" | "run"): Promise<void> {
  const result = await controller.copy(field);
  if (result === "copied") toastController.success(t("selfConnection.copied"));
  else if (result === "failed") toastController.error(t("selfConnection.copyFailed"));
}
function visibilityChanged(): void {
  stopTimer();
  if (document.visibilityState !== "visible") { controller.pause(); return; }
  if (controller.state.open) { void poll(); timer = window.setInterval(() => { void poll(); }, 60_000); }
}
const stopScope = onAccountScopeChange(close);
const stopVerification = onAccountVerificationChange((value) => { verification.value = value; if (value.pending || value.failed) close(); });
onMounted(() => document.addEventListener("visibilitychange", visibilityChanged));
onBeforeUnmount(() => { document.removeEventListener("visibilitychange", visibilityChanged); stopScope(); stopVerification(); close(); });
defineExpose({ open, close, isOpen: () => controller.state.open });
</script>

<template>
  <Dialog :open="state.open" @update:open="(value) => { if (!value) close(); }">
    <DialogContent class="min-w-0 shadow-none sm:max-w-4xl" data-self-connection-guide>
      <DialogHeader><DialogTitle>{{ t("selfConnection.title") }}</DialogTitle><DialogDescription>{{ t("selfConnection.description") }}</DialogDescription></DialogHeader>
      <div class="flex min-w-0 flex-col gap-4">
        <div class="flex min-w-0 flex-col gap-2"><Label for="connection-name">{{ t("selfConnection.name") }}</Label><Select :model-value="state.name" @update:model-value="controller.selectName(String($event))"><SelectTrigger id="connection-name"><SelectValue /></SelectTrigger><SelectContent><SelectGroup><SelectItem v-for="option in state.names" :key="option.name" :value="option.name"><span class="font-mono">{{ option.name }}</span><span class="text-xs text-muted-foreground"> · {{ option.kind === 'logical' ? t('selfConnection.logical') : t('selfConnection.physical') }}</span></SelectItem></SelectGroup></SelectContent></Select><p class="break-all font-mono text-xs text-muted-foreground" data-connection-name>{{ state.name }}</p></div>
        <p v-if="state.loading" role="status" class="py-6 text-sm text-muted-foreground">{{ t("common.loading") }}</p>
        <SelfErrorNotice v-else-if="state.error === 'failed'" context="query" :reason="state.queryReason" :title="t('selfConnection.errors.failed')" retry-read @retry="retry" />
        <div v-else-if="state.error" role="alert" class="flex flex-col items-start gap-3 text-sm"><p>{{ t(`selfConnection.errors.${state.error}`) }}</p><Button variant="outline" size="sm" @click="retry">{{ t("common.retry") }}</Button></div>
        <template v-else-if="state.connection && cell && example">
          <div class="grid min-w-0 gap-4 sm:grid-cols-2">
            <div class="flex min-w-0 flex-col gap-2"><Label for="connection-cell">{{ t("selfConnection.cell") }}</Label><Select :model-value="state.cellKey" @update:model-value="controller.selectCell(String($event))"><SelectTrigger id="connection-cell"><SelectValue /></SelectTrigger><SelectContent><SelectGroup><SelectItem v-for="item in state.connection.cells" :key="connectionCellKey(item)" :value="connectionCellKey(item)">{{ t(`selfRecords.protocolValue.${item.protocol}`) }} · {{ t(`selfRecords.operationValue.${item.operation}`) }}</SelectItem></SelectGroup></SelectContent></Select></div>
            <div v-if="cell.shapes.length > 1" class="flex min-w-0 flex-col gap-2"><Label for="connection-shape">{{ t("selfConnection.shape") }}</Label><Select :model-value="state.shape" @update:model-value="controller.selectShape(String($event))"><SelectTrigger id="connection-shape"><SelectValue /></SelectTrigger><SelectContent><SelectGroup><SelectItem v-for="item in cell.shapes" :key="item.kind" :value="item.kind">{{ t(`selfConnection.shapes.${item.kind}`) }}</SelectItem></SelectGroup></SelectContent></Select></div>
            <div class="flex min-w-0 flex-col gap-2"><Label for="connection-mode">{{ t("selfConnection.mode") }}</Label><Select :model-value="state.stream ? 'stream' : 'ordinary'" @update:model-value="controller.selectStream($event === 'stream')"><SelectTrigger id="connection-mode"><SelectValue /></SelectTrigger><SelectContent><SelectGroup><SelectItem v-if="shape?.non_stream && cell.non_stream" value="ordinary">{{ t("selfConnection.ordinary") }}</SelectItem><SelectItem v-if="shape?.stream && cell.stream" value="stream">{{ t("selfConnection.stream") }}</SelectItem></SelectGroup></SelectContent></Select></div>
          </div>
          <Tabs :model-value="state.language" @update:model-value="controller.selectLanguage(String($event))" class="min-w-0 gap-4"><div class="flex flex-wrap items-center justify-between gap-2"><TabsList><TabsTrigger value="curl">cURL</TabsTrigger><TabsTrigger value="python">Python</TabsTrigger><TabsTrigger value="typescript">TypeScript</TabsTrigger></TabsList><Popover><PopoverTrigger as-child><Button variant="ghost" size="sm">{{ t("selfConnection.help") }}</Button></PopoverTrigger><PopoverContent class="max-w-[calc(100vw-2rem)] text-sm"><p>{{ t("selfConnection.helpText") }}</p></PopoverContent></Popover></div>
          <TabsContent :value="state.language" class="flex min-w-0 flex-col gap-4">
          <section v-if="example.install" class="flex min-w-0 flex-col gap-2"><div class="flex items-center justify-between gap-2"><h3 class="text-sm font-medium">{{ t("selfConnection.install") }}</h3><Button variant="ghost" size="sm" @click="copy('install')">{{ t("selfConnection.copyInstall") }}</Button></div><pre class="min-w-0 overflow-x-auto rounded-md bg-muted p-3 font-mono text-xs" tabindex="0" data-connection-install><code>{{ example.install }}</code></pre></section>
          <section class="flex min-w-0 flex-col gap-2"><div class="flex flex-wrap items-center justify-between gap-2"><h3 class="text-sm font-medium">{{ t("selfConnection.code", { file: example.filename }) }}</h3><Button variant="outline" size="sm" @click="copy('code')" data-connection-copy>{{ t("selfConnection.copyCode") }}</Button></div><p v-if="example.inputFiles.length" class="text-xs text-muted-foreground">{{ t("selfConnection.localFile", { files: example.inputFiles.join(', ') }) }}</p><pre class="max-h-96 min-w-0 overflow-auto rounded-md bg-muted p-3 font-mono text-xs leading-relaxed" tabindex="0" data-connection-code><code>{{ example.code }}</code></pre></section>
          <section class="flex min-w-0 flex-col gap-2"><div class="flex items-center justify-between gap-2"><h3 class="text-sm font-medium">{{ t("selfConnection.run") }}</h3><Button variant="ghost" size="sm" @click="copy('run')">{{ t("selfConnection.copyRun") }}</Button></div><pre class="min-w-0 overflow-x-auto rounded-md bg-muted p-3 font-mono text-xs" tabindex="0" data-connection-run><code>{{ example.run }}</code></pre></section>
          </TabsContent></Tabs>
          <p class="text-xs text-muted-foreground">{{ t("selfConnection.asOf", { time: formatTimestamp(state.connection.as_of_ms, locale) }) }}</p>
        </template>
      </div>
      <DialogFooter><Button variant="outline" @click="close">{{ t("common.close") }}</Button></DialogFooter>
    </DialogContent>
  </Dialog>
</template>
