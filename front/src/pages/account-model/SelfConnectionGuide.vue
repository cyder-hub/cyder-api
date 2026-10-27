<script setup lang="ts">
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { computed, onBeforeUnmount, ref } from "vue";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import { useAppI18n } from "@/i18n";
import { currentAccountGeneration, accountVerificationState, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { getSelfModelConnection } from "@/services/selfConnection";
import { toastController } from "@/services/uiFeedback";
import { copyText } from "@/utils/clipboard";
import { createConnectionGuideState, connectionCellKey, type ConnectionNameOption } from "./connectionGuideState";

const emit = defineEmits<{ stale: [] }>();
const props = defineProps<{ accessStateId: string | null }>();
const { t } = useAppI18n();
const revision = ref(0);
const verification = ref(accountVerificationState());
const controller = createConnectionGuideState({ fetch: getSelfModelConnection, generation: currentAccountGeneration,
  accessStateId: () => props.accessStateId,
  blocked: () => verification.value.pending || verification.value.failed || document.visibilityState !== "visible",
  origin: () => window.location.origin, copy: copyText }, () => { revision.value++; });
const state = computed(() => { revision.value; return { ...controller.state }; });
const cell = computed(() => { state.value; return controller.cell(); });
const example = computed(() => { state.value; return controller.example(); });
const shape = computed(() => cell.value?.shapes.find((value) => value.kind === state.value.shape));
function close(): void {controller.close();}
async function open(names: ConnectionNameOption[], name: string): Promise<void> {
  await controller.open(names, name);
  if (controller.state.error === "changed") emit("stale");
}
async function retry(): Promise<void> { await controller.load(); if (controller.state.error === "unavailable"||controller.state.error === "changed") emit("stale"); }
async function copy(): Promise<void> {
  const result = await controller.copy("code");
  if (result === "copied") toastController.success(t("selfConnection.copied"));
  else if (result === "failed") toastController.error(t("selfConnection.copyFailed"));
}
const stopScope = onAccountScopeChange(close);
const stopVerification = onAccountVerificationChange((value) => { verification.value = value; if (value.pending || value.failed) close(); });
onBeforeUnmount(() => {stopScope(); stopVerification(); close(); });
defineExpose({ open, close, isOpen: () => controller.state.open });
</script>

<template>
  <Dialog :open="state.open" @update:open="(value) => { if (!value) close(); }">
    <DialogContent class="h-[min(38rem,calc(100dvh-1rem))] min-w-0 overflow-hidden shadow-none sm:max-w-4xl" data-self-connection-guide>
      <DialogHeader><DialogTitle>{{ t("selfConnection.title") }}</DialogTitle></DialogHeader>
      <div class="flex min-h-0 min-w-0 flex-1 flex-col gap-4 overflow-y-auto">
        <div class="flex min-w-0 flex-col gap-2">
          <Label id="connection-name-label">{{ t("selfConnection.name") }}</Label>
          <RadioGroup :model-value="state.name" orientation="horizontal" class="flex flex-wrap gap-x-5 gap-y-2" aria-labelledby="connection-name-label" @update:model-value="controller.selectName(String($event))" data-connection-name>
            <label v-for="option in state.names" :key="option.name" class="flex min-w-0 cursor-pointer items-center gap-2 py-1 text-sm">
              <RadioGroupItem :value="option.name" /><span class="min-w-0 break-all font-mono text-xs">{{ option.name }}</span><span class="shrink-0 text-xs text-muted-foreground">{{ option.kind === 'logical' ? t('selfConnection.logical') : t('selfConnection.physical') }}</span>
            </label>
          </RadioGroup>
        </div>
        <p v-if="state.loading" role="status" class="py-6 text-sm text-muted-foreground">{{ t("common.loading") }}</p>
        <SelfErrorNotice v-else-if="state.error === 'failed'" context="query" :reason="state.queryReason" :title="t('selfConnection.errors.failed')" retry-read @retry="retry" />
        <div v-else-if="state.error" role="alert" class="flex flex-col items-start gap-3 text-sm"><p>{{ t(`selfConnection.errors.${state.error}`) }}</p><Button variant="outline" size="sm" @click="retry">{{ t("common.retry") }}</Button></div>
        <template v-else-if="state.connection && cell && example">
          <div class="flex min-w-0 flex-col gap-2">
            <Label id="connection-cell-label">{{ t("selfConnection.cell") }}</Label>
            <RadioGroup :model-value="state.cellKey" orientation="horizontal" class="flex flex-wrap gap-x-5 gap-y-2" aria-labelledby="connection-cell-label" @update:model-value="controller.selectCell(String($event))" data-connection-cell>
              <label v-for="item in state.connection.cells" :key="connectionCellKey(item)" class="flex cursor-pointer items-center gap-2 py-1 text-sm"><RadioGroupItem :value="connectionCellKey(item)" />{{ t(`selfRecords.protocolValue.${item.protocol}`) }} · {{ t(`selfRecords.operationValue.${item.operation}`) }}</label>
            </RadioGroup>
          </div>
          <div v-if="cell.shapes.length > 1" class="flex min-w-0 flex-col gap-2">
            <Label id="connection-shape-label">{{ t("selfConnection.shape") }}</Label>
            <RadioGroup :model-value="state.shape" orientation="horizontal" class="flex flex-wrap gap-x-5 gap-y-2" aria-labelledby="connection-shape-label" @update:model-value="controller.selectShape(String($event))" data-connection-shape>
              <label v-for="item in cell.shapes" :key="item.kind" class="flex cursor-pointer items-center gap-2 py-1 text-sm"><RadioGroupItem :value="item.kind" />{{ t(`selfConnection.shapes.${item.kind}`) }}</label>
            </RadioGroup>
          </div>
          <div class="flex min-w-0 flex-col items-start gap-4">
            <div class="flex flex-col gap-2">
              <Label id="connection-mode-label">{{ t("selfConnection.mode") }}</Label>
              <RadioGroup :model-value="state.stream ? 'stream' : 'ordinary'" orientation="horizontal" class="flex flex-wrap gap-5" aria-labelledby="connection-mode-label" @update:model-value="controller.selectStream($event === 'stream')" data-connection-mode>
                <label v-if="shape?.non_stream && cell.non_stream" class="flex cursor-pointer items-center gap-2 py-1 text-sm"><RadioGroupItem value="ordinary" />{{ t("selfConnection.ordinary") }}</label>
                <label v-if="shape?.stream && cell.stream" class="flex cursor-pointer items-center gap-2 py-1 text-sm"><RadioGroupItem value="stream" />{{ t("selfConnection.stream") }}</label>
              </RadioGroup>
            </div>
            <RadioGroup :model-value="state.language" orientation="horizontal" class="flex flex-wrap justify-start gap-4" :aria-label="t('selfConnection.language')" @update:model-value="controller.selectLanguage(String($event))" data-connection-language>
              <label v-for="language in ['curl', 'python', 'typescript']" :key="language" class="flex cursor-pointer items-center gap-2 py-1 text-sm"><RadioGroupItem :value="language" />{{ language === 'curl' ? 'cURL' : language === 'python' ? 'Python' : 'TypeScript' }}</label>
            </RadioGroup>
          </div>
          <section class="flex min-h-40 min-w-0 flex-1 flex-col gap-2">
            <div class="flex justify-end"><Button variant="outline" size="sm" @click="copy" data-connection-copy>{{ t("selfConnection.copyCode") }}</Button></div>
            <pre class="min-h-32 min-w-0 flex-1 overflow-y-auto whitespace-pre-wrap break-words rounded-md bg-muted p-3 font-mono text-xs leading-relaxed [overflow-wrap:anywhere]" tabindex="0" data-connection-code><code>{{ example.code }}</code></pre>
          </section>
        </template>
      </div>
    </DialogContent>
  </Dialog>
</template>
