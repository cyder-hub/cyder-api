<script setup lang="ts">
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { computed, onBeforeUnmount, ref } from "vue";
import { Check, Copy } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import { Skeleton } from "@/components/ui/skeleton";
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
const copiedKey = ref<string | null>(null);
const verification = ref(accountVerificationState());
const controller = createConnectionGuideState(
  {
    fetch: getSelfModelConnection,
    generation: currentAccountGeneration,
    accessStateId: () => props.accessStateId,
    blocked: () => verification.value.pending || verification.value.failed || document.visibilityState !== "visible",
    origin: () => window.location.origin,
    copy: copyText,
  },
  () => {
    revision.value++;
  },
);
const state = computed(() => {
  revision.value;
  return { ...controller.state };
});
const cell = computed(() => {
  state.value;
  return controller.cell();
});
const example = computed(() => {
  state.value;
  return controller.example();
});
const shape = computed(() => cell.value?.shapes.find((value) => value.kind === state.value.shape));
const currentExampleKey = computed(() => `${state.value.name}:${state.value.cellKey}:${state.value.shape}:${state.value.stream}:${state.value.language}`);
const isCopied = computed(() => copiedKey.value !== null && copiedKey.value === currentExampleKey.value);

function close(): void {
  copiedKey.value = null;
  controller.close();
}
async function open(names: ConnectionNameOption[], name: string): Promise<void> {
  copiedKey.value = null;
  await controller.open(names, name);
  if (controller.state.error === "changed") emit("stale");
}
async function retry(): Promise<void> {
  await controller.load();
  if (controller.state.error === "unavailable" || controller.state.error === "changed") emit("stale");
}
async function copy(): Promise<void> {
  const key = currentExampleKey.value;
  const result = await controller.copy("code");
  if (result === "copied") {
    copiedKey.value = key;
    toastController.success(t("selfConnection.copied"));
  } else if (result === "failed") {
    toastController.error(t("selfConnection.copyFailed"));
  }
}

const stopScope = onAccountScopeChange(close);
const stopVerification = onAccountVerificationChange((value) => {
  verification.value = value;
  if (value.pending || value.failed) close();
});
onBeforeUnmount(() => {
  stopScope();
  stopVerification();
  close();
});
defineExpose({ open, close, isOpen: () => controller.state.open });

const pillClass =
  "h-auto min-h-8 w-auto cursor-pointer rounded-md border border-gray-200 bg-white px-2.5 py-1.5 text-left text-xs font-medium text-gray-600 hover:border-gray-300 hover:bg-gray-50 hover:text-gray-900 data-[state=checked]:border-gray-900 data-[state=checked]:bg-gray-900 data-[state=checked]:text-white";
const segmentedItemClass =
  "h-7 w-auto cursor-pointer rounded-md border border-transparent bg-transparent px-2.5 text-xs font-medium text-gray-500 hover:text-gray-900 data-[state=checked]:border-gray-200/90 data-[state=checked]:bg-white data-[state=checked]:text-gray-900 data-[state=checked]:shadow-2xs";
</script>

<template>
  <Dialog :open="state.open" @update:open="(value) => { if (!value) close(); }">
    <DialogContent
      class="flex h-[min(36rem,calc(100dvh-1rem))] min-w-0 flex-col gap-0 overflow-hidden border-gray-200/90 p-0 [padding-bottom:0] shadow-sm sm:max-w-4xl sm:gap-0 sm:p-0 sm:[padding-bottom:0]"
      data-self-connection-guide
    >
      <DialogHeader class="border-b border-gray-100 px-5 py-3.5 pr-12 sm:px-6">
        <DialogTitle>{{ t("selfConnection.title") }}</DialogTitle>
      </DialogHeader>

      <div class="flex min-h-0 min-w-0 flex-1 flex-col overflow-y-auto lg:grid lg:grid-cols-[minmax(0,22rem)_minmax(0,1fr)] lg:divide-x lg:divide-gray-100 lg:overflow-hidden">
        <!-- Left Panel: Configuration Parameters -->
        <div class="flex shrink-0 min-w-0 flex-col gap-5 px-5 py-4 sm:px-6 lg:min-h-0 lg:overflow-y-auto">
          <!-- Public Callable Name -->
          <div class="flex min-w-0 flex-col gap-2">
            <Label id="connection-name-label" class="text-xs font-medium text-gray-500">{{ t("selfConnection.name") }}</Label>
            <RadioGroup :model-value="state.name"
              orientation="horizontal"
              class="flex flex-wrap gap-1.5"
              aria-labelledby="connection-name-label"
              data-connection-name
              @update:model-value="controller.selectName(String($event))"
            >
              <RadioGroupItem
                v-for="option in state.names"
                :key="option.name"
                :value="option.name"
                :class="pillClass"
                class="max-w-full"
              >
                <span class="flex min-w-0 items-center gap-1.5">
                  <span class="min-w-0 break-all font-mono text-[11px] leading-4">{{ option.name }}</span>
                  <span
                    class="shrink-0 rounded px-1 py-0.5 text-[10px] leading-none font-normal opacity-75"
                    :class="state.name === option.name ? 'bg-white/15 text-white' : 'bg-gray-100 text-gray-500'"
                  >
                    {{ option.kind === 'logical' ? t('selfConnection.logical') : t('selfConnection.physical') }}
                  </span>
                </span>
              </RadioGroupItem>
            </RadioGroup>
          </div>

          <template v-if="state.loading">
            <span role="status" class="sr-only">{{ t("common.loading") }}</span>
            <div class="space-y-2">
              <Skeleton class="h-3.5 w-20" />
              <div class="flex flex-wrap gap-1.5">
                <Skeleton class="h-8 w-28 rounded-md" />
                <Skeleton class="h-8 w-32 rounded-md" />
              </div>
            </div>
            <div class="space-y-2">
              <Skeleton class="h-3.5 w-16" />
              <Skeleton class="h-9 w-36 rounded-lg" />
            </div>
          </template>

          <SelfErrorNotice
            v-else-if="state.error === 'failed'"
            context="query"
            :reason="state.queryReason"
            :title="t('selfConnection.errors.failed')"
            retry-read
            @retry="retry"
          />

          <div
            v-else-if="state.error"
            role="alert"
            class="flex flex-col items-start gap-3 rounded-lg border border-gray-200 bg-gray-50/70 p-3.5 text-xs text-gray-700"
          >
            <p>{{ t(`selfConnection.errors.${state.error}`) }}</p>
            <Button variant="outline" size="sm" class="h-8 bg-white text-xs" @click="retry">{{ t("common.retry") }}</Button>
          </div>

          <template v-else-if="state.connection && cell && example">
            <!-- Protocol & Operation -->
            <div class="flex min-w-0 flex-col gap-2">
              <Label id="connection-cell-label" class="text-xs font-medium text-gray-500">{{ t("selfConnection.cell") }}</Label>
              <RadioGroup
                :model-value="state.cellKey"
                orientation="horizontal"
                class="flex flex-wrap gap-1.5"
                aria-labelledby="connection-cell-label"
                data-connection-cell
                @update:model-value="controller.selectCell(String($event))"
              >
                <RadioGroupItem
                  v-for="item in state.connection.cells"
                  :key="connectionCellKey(item)"
                  :value="connectionCellKey(item)"
                  :class="pillClass"
                >
                  {{ t(`selfRecords.protocolValue.${item.protocol}`) }} · {{ t(`selfRecords.operationValue.${item.operation}`) }}
                </RadioGroupItem>
              </RadioGroup>
            </div>

            <!-- Input / Output Shape -->
            <div v-if="cell.shapes.length > 1" class="flex min-w-0 flex-col gap-2">
              <Label id="connection-shape-label" class="text-xs font-medium text-gray-500">{{ t("selfConnection.shape") }}</Label>
              <RadioGroup
                :model-value="state.shape"
                orientation="horizontal"
                class="flex flex-wrap gap-1.5"
                aria-labelledby="connection-shape-label"
                data-connection-shape
                @update:model-value="controller.selectShape(String($event))"
              >
                <RadioGroupItem
                  v-for="item in cell.shapes"
                  :key="item.kind"
                  :value="item.kind"
                  :class="pillClass"
                >
                  {{ t(`selfConnection.shapes.${item.kind}`) }}
                </RadioGroupItem>
              </RadioGroup>
            </div>

            <!-- Response Mode -->
            <div class="flex min-w-0 flex-col items-start gap-2">
              <Label id="connection-mode-label" class="text-xs font-medium text-gray-500">{{ t("selfConnection.mode") }}</Label>
              <RadioGroup
                :model-value="state.stream ? 'stream' : 'ordinary'"
                orientation="horizontal"
                class="inline-flex items-center gap-0.5 rounded-lg border border-gray-200/80 bg-gray-100/80 p-0.5"
                aria-labelledby="connection-mode-label"
                data-connection-mode
                @update:model-value="controller.selectStream($event === 'stream')"
              >
                <RadioGroupItem
                  v-if="shape?.non_stream && cell.non_stream"
                  value="ordinary"
                  :class="segmentedItemClass"
                >
                  {{ t("selfConnection.ordinary") }}
                </RadioGroupItem>
                <RadioGroupItem
                  v-if="shape?.stream && cell.stream"
                  value="stream"
                  :class="segmentedItemClass"
                >
                  {{ t("selfConnection.stream") }}
                </RadioGroupItem>
              </RadioGroup>
            </div>
          </template>
        </div>

        <!-- Right Panel: Code Workbench -->
        <section class="flex min-h-72 shrink-0 min-w-0 flex-col border-t border-gray-100 bg-gray-50/40 px-5 py-4 sm:px-6 lg:min-h-0 lg:flex-1 lg:border-t-0">
          <div
            v-if="state.loading"
            class="flex min-h-48 flex-1 flex-col overflow-hidden rounded-lg border border-gray-200/90 bg-white"
          >
            <div class="flex items-center justify-between gap-2 border-b border-gray-100 bg-gray-50/70 px-3 py-2">
              <Skeleton class="h-7 w-44 rounded-md" />
              <Skeleton class="h-7 w-20 rounded-md" />
            </div>
            <div class="space-y-2.5 p-4">
              <Skeleton class="h-3.5 w-3/4" />
              <Skeleton class="h-3.5 w-1/2" />
              <Skeleton class="h-3.5 w-5/6" />
              <Skeleton class="h-3.5 w-2/3" />
              <Skeleton class="h-3.5 w-3/5" />
            </div>
          </div>

          <div
            v-else-if="state.connection && cell && example"
            class="flex min-h-48 min-w-0 flex-1 flex-col overflow-hidden rounded-lg border border-gray-200/90 bg-white"
          >
            <div class="flex flex-wrap items-center justify-between gap-2 border-b border-gray-100 bg-gray-50/70 px-3 py-2">
              <RadioGroup
                :model-value="state.language"
                orientation="horizontal"
                class="inline-flex items-center gap-0.5 rounded-lg border border-gray-200/80 bg-gray-100/80 p-0.5"
                :aria-label="t('selfConnection.language')"
                data-connection-language
                @update:model-value="controller.selectLanguage(String($event))"
              >
                <RadioGroupItem
                  v-for="language in ['curl', 'python', 'typescript']"
                  :key="language"
                  :value="language"
                  :class="segmentedItemClass"
                >
                  {{ language === 'curl' ? 'cURL' : language === 'python' ? 'Python' : 'TypeScript' }}
                </RadioGroupItem>
              </RadioGroup>

              <Button
                variant="outline"
                size="sm"
                class="h-7 gap-1.5 bg-white px-2.5 text-xs text-gray-700 hover:bg-gray-50 hover:text-gray-900"
                data-connection-copy
                @click="copy"
              >
                <Check v-if="isCopied" class="size-3.5 text-emerald-600" aria-hidden="true" />
                <Copy v-else class="size-3.5 text-gray-500" aria-hidden="true" />
                <span>{{ t("selfConnection.copyCode") }}</span>
              </Button>
            </div>

            <pre
              class="min-h-32 min-w-0 flex-1 overflow-y-auto whitespace-pre-wrap break-words bg-white p-4 font-mono text-xs leading-6 text-gray-800 [overflow-wrap:anywhere]"
              tabindex="0"
              data-connection-code
            ><code>{{ example.code }}</code></pre>
          </div>
        </section>
      </div>
    </DialogContent>
  </Dialog>
</template>
