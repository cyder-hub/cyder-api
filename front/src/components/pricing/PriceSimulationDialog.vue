<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { isAxiosError } from "axios";
import { Calculator, Loader2, Plus, Trash2 } from "lucide-vue-next";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Checkbox } from "@/components/ui/checkbox";
import { Badge } from "@/components/ui/badge";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { simulatePrice, type PriceSimulationResponse, type PriceSimulationTarget } from "@/services/priceSimulation";
import { usePricingQuantityText } from "@/pages/rate-card/composables/pricingQuantity";
import { formatPicoAmountString, formatRatioPercent } from "@/utils/exactAmounts";
import { normalizeError } from "@/utils/error";
import { applyPreset, buildSimulationUsage, canAcceptSimulation, emptyUsageDraft, labelToken, presetsForScene, selectorLabelId, simulationPricingAt, simulationSignature, specLabels, totalInputQuantity, type SimulationPreset } from "./priceSimulationState";

const quantityText = usePricingQuantityText();
const props = withDefaults(
  defineProps<{ target: PriceSimulationTarget | null; layer?: "base" | "nested"; subtitle?: string }>(),
  { layer: "base", subtitle: undefined },
);
const open = defineModel<boolean>("open", { required: true });
const { t } = useI18n();
const scene = computed(() => props.target?.scene ?? "CONVERSATION");
const draft = ref(emptyUsageDraft(scene.value));
const preset = ref<SimulationPreset>(presetsForScene(scene.value)[0]!);
const size = ref("1024x1024");
const localTime = ref("");
const busy = ref(false);
const result = ref<PriceSimulationResponse | null>(null);
const stale = ref(false);
const error = ref<string | null>(null);
let serial = 0;
let controller: AbortController | null = null;
const signature = computed(() => simulationSignature(props.target, draft.value, localTime.value));
const pricingAt = computed(() => Date.parse(localTime.value));
const pricing = computed(() => simulationPricingAt(props.target, pricingAt.value));
const built = computed(() => buildSimulationUsage(scene.value, draft.value, pricing.value));
const totalInput = computed(() => totalInputQuantity(draft.value));
const imageScene = computed(() => ["CONVERSATION", "IMAGE_GENERATION", "IMAGE_EDIT", "HOSTED_IMAGE_TOOL"].includes(scene.value));
const resolutions = computed(() => specLabels(pricing.value, "resolution_tier"));
const qualities = computed(() => specLabels(pricing.value, "quality"));
const canRun = computed(() => props.target !== null && (props.target.kind === "MODEL_BINDING" || props.target.pricing !== null) && built.value.ok && Number.isFinite(pricingAt.value) && pricingAt.value >= 0);
function currentLocalTime(): string {
  const now = new Date();
  return new Date(now.getTime() - now.getTimezoneOffset() * 60_000).toISOString().slice(0, 16);
}
function invalidate(): void {
  serial += 1;
  controller?.abort(); controller = null;
  busy.value = false; error.value = null;
  if (result.value) stale.value = true;
}
function choosePreset(value: unknown): void {
  preset.value = String(value) as SimulationPreset;
  draft.value = applyPreset(scene.value, preset.value, size.value);
}
function chooseSize(value: unknown): void {
  size.value = String(value);
  if (preset.value === "oneImage" || preset.value === "fourImages") draft.value = applyPreset(scene.value, preset.value, size.value);
}
function addImage(): void {
  if (draft.value.images.length < 32) draft.value.images.push({ width: "", height: "", resolution: "", quality: "", unknown: true });
}
async function run(): Promise<void> {
  if (!canRun.value || !props.target || !built.value.ok || busy.value) return;
  invalidate();
  const ticket = { serial, signature: signature.value };
  const abort = new AbortController(); controller = abort;
  busy.value = true;
  try {
    const response = await simulatePrice(props.target, pricingAt.value, built.value.usage, abort.signal);
    if (canAcceptSimulation(serial, signature.value, open.value, ticket)) { result.value = response; stale.value = false; }
  } catch (cause) {
    if (canAcceptSimulation(serial, signature.value, open.value, ticket)) error.value = isAxiosError(cause) && cause.response?.data?.symbol === "PRICE_SIMULATION_CONTEXT_CONFLICT"
      ? t("priceSimulation.contextConflict") : normalizeError(cause, t("priceSimulation.failed")).message;
  } finally {
    if (canAcceptSimulation(serial, signature.value, open.value, ticket)) { busy.value = false; controller = null; }
  }
}
watch(signature, invalidate, { flush: "sync" });
watch(scene, () => { preset.value = presetsForScene(scene.value)[0]!; draft.value = applyPreset(scene.value, preset.value, size.value); });
watch(open, value => {
  invalidate(); result.value = null; stale.value = false;
  if (value) { localTime.value = currentLocalTime(); preset.value = presetsForScene(scene.value)[0]!; draft.value = applyPreset(scene.value, preset.value, size.value); }
}, { immediate: true });
onBeforeUnmount(() => { invalidate(); result.value = null; });
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent :layer="layer" class="flex max-h-[85vh] flex-col gap-0 overflow-hidden p-0 sm:max-w-3xl" data-price-simulation>
      <DialogHeader class="shrink-0 border-b border-gray-100 px-6 py-4">
        <DialogTitle>{{ $t("priceSimulation.title") }}</DialogTitle>
        <DialogDescription>{{ props.subtitle || $t(target?.kind === "MODEL_BINDING" ? "priceSimulation.savedContext" : "priceSimulation.draftContext") }}</DialogDescription>
      </DialogHeader>
      <div class="flex-1 space-y-4 overflow-y-auto px-6 py-4">
        <div class="grid gap-3 rounded-xl border border-gray-200/80 bg-gray-50/50 p-3.5 sm:grid-cols-2">
          <div class="space-y-1.5">
            <Label for="simulation-preset" class="text-xs text-gray-700">{{ $t("priceSimulation.preset") }}</Label>
            <Select :model-value="preset" @update:model-value="choosePreset"><SelectTrigger id="simulation-preset" class="w-full bg-white"><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="item in presetsForScene(scene)" :key="item" :value="item">{{ $t(`priceSimulation.presets.${item}`) }}</SelectItem></SelectContent></Select>
          </div>
          <div class="space-y-1.5">
            <Label for="simulation-time" class="text-xs text-gray-700">{{ $t("priceSimulation.time") }}</Label>
            <Input id="simulation-time" v-model="localTime" type="datetime-local" step="60" class="bg-white font-mono text-sm" />
          </div>
        </div>
        <div class="space-y-3 rounded-xl border border-gray-200/80 bg-white p-4">
          <p class="text-xs leading-5 text-gray-500">{{ $t("priceSimulation.usageHint") }}</p>
          <div class="grid gap-x-5 gap-y-3 sm:grid-cols-2">
            <div v-for="quantity in draft.quantities" :key="quantity.id" class="space-y-1.5">
              <Label :for="`simulation-${quantity.id}`" class="text-xs text-gray-700">{{ $t(`rateCard.selectors.${quantity.id}`) }}</Label>
              <div class="flex items-center gap-3">
                <Input :id="`simulation-${quantity.id}`" v-model="quantity.quantity" inputmode="numeric" :disabled="quantity.unknown" class="min-w-0 flex-1 font-mono text-sm" />
                <div class="flex shrink-0 items-center gap-1.5"><Checkbox :id="`simulation-unknown-${quantity.id}`" :model-value="quantity.unknown" @update:model-value="quantity.unknown = $event === true" /><Label :for="`simulation-unknown-${quantity.id}`" class="cursor-pointer text-xs text-gray-600">{{ $t("priceSimulation.unknown") }}</Label></div>
              </div>
            </div>
          </div>
          <p v-if="draft.quantities.some(value => value.id === 'token_input_uncached')" class="rounded-md bg-gray-50 px-2.5 py-1.5 font-mono text-xs text-gray-600">{{ $t("priceSimulation.totalInput") }}: {{ totalInput ?? $t("priceSimulation.unknown") }}</p>
        </div>
        <div v-if="imageScene" class="space-y-3 rounded-xl border border-gray-200/80 bg-white p-4">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <h3 class="text-sm font-semibold text-gray-900">{{ $t("priceSimulation.images") }}</h3>
            <Button variant="outline" size="sm" :disabled="draft.images.length >= 32" @click="addImage"><Plus class="h-3.5 w-3.5" />{{ $t("priceSimulation.addImage") }}</Button>
          </div>
          <div v-if="preset === 'oneImage' || preset === 'fourImages'" class="space-y-1.5">
            <Label for="simulation-size" class="text-xs text-gray-700">{{ $t("priceSimulation.sizePreset") }}</Label>
            <Select :model-value="size" @update:model-value="chooseSize"><SelectTrigger id="simulation-size" class="w-full sm:w-52"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="1024x1024">1024 × 1024</SelectItem><SelectItem value="1024x1536">1024 × 1536</SelectItem><SelectItem value="1536x1024">1536 × 1024</SelectItem></SelectContent></Select>
          </div>
          <p class="text-xs leading-5 text-gray-500">{{ $t("priceSimulation.imageHint") }}</p>
          <div v-for="(image, index) in draft.images" :key="index" class="space-y-3 rounded-lg border border-gray-100 bg-gray-50/50 p-3">
            <div class="flex items-center justify-between gap-2">
              <div class="flex items-center gap-2"><span class="text-xs font-medium text-gray-700">{{ $t("priceSimulation.imageNumber", { number: index + 1 }) }}</span><Checkbox :id="`simulation-image-unknown-${index}`" :model-value="image.unknown" @update:model-value="image.unknown = $event === true" /><Label :for="`simulation-image-unknown-${index}`" class="cursor-pointer text-xs text-gray-600">{{ $t("priceSimulation.unknown") }}</Label></div>
              <Button variant="ghost" size="icon" :aria-label="$t('priceSimulation.removeImage')" @click="draft.images.splice(index, 1)"><Trash2 class="size-4 text-gray-400 hover:text-red-600" /></Button>
            </div>
            <div v-if="!image.unknown" class="grid grid-cols-2 gap-3">
              <div class="space-y-1"><Label :for="`simulation-width-${index}`" class="text-xs">{{ $t("priceSimulation.width") }}</Label><Input :id="`simulation-width-${index}`" v-model="image.width" inputmode="numeric" class="bg-white font-mono text-sm" /></div>
              <div class="space-y-1"><Label :for="`simulation-height-${index}`" class="text-xs">{{ $t("priceSimulation.height") }}</Label><Input :id="`simulation-height-${index}`" v-model="image.height" inputmode="numeric" class="bg-white font-mono text-sm" /></div>
              <div v-for="field in (['resolution', 'quality'] as const)" :key="field" class="space-y-1">
                <Label :for="`simulation-${field}-${index}`" class="text-xs">{{ $t(`priceSimulation.${field}`) }}</Label>
                <Select :model-value="image[field] || 'NONE'" @update:model-value="image[field] = $event === 'NONE' ? '' : String($event)"><SelectTrigger :id="`simulation-${field}-${index}`" class="w-full bg-white"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="NONE">{{ $t("priceSimulation.notSpecified") }}</SelectItem><SelectItem v-for="label in field === 'resolution' ? resolutions : qualities" :key="labelToken(label)" :value="labelToken(label)">{{ label.namespace }} / {{ label.value }}</SelectItem></SelectContent></Select>
              </div>
            </div>
          </div>
        </div>
        <p v-if="!built.ok" role="alert" class="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-700">{{ $t(`priceSimulation.errors.${built.error}`) }}</p>
        <p v-if="target?.kind === 'DRAFT' && !target.pricing" role="alert" class="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-700">{{ $t("priceSimulation.invalidDraft") }}</p>
        <p v-if="error" role="alert" class="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-700">{{ error }}</p>
        <section v-if="result" class="space-y-3 rounded-xl border border-gray-200/80 bg-gray-50/50 p-4" aria-live="polite" data-simulation-result>
          <div class="flex flex-wrap items-center gap-2"><h3 class="text-sm font-semibold text-gray-900">{{ $t("priceSimulation.result") }}</h3><Badge variant="outline" class="bg-white font-medium">{{ $t(`priceSimulation.coverage.${result.coverage}`) }}</Badge><Badge v-if="stale" variant="outline" class="border-amber-200 bg-amber-50 text-amber-800">{{ $t("priceSimulation.stale") }}</Badge></div>
          <p v-if="stale" class="text-xs text-amber-800">{{ $t("priceSimulation.staleHint") }}</p>
          <p v-if="result.unavailable_reason" class="text-sm text-gray-600">{{ $t(`priceSimulation.unavailable.${result.unavailable_reason}`) }}</p>
          <dl class="grid gap-2.5 text-sm sm:grid-cols-2" :class="{ 'opacity-60': stale }">
            <div v-if="result.subtotal_before_adjustment_picos !== null" class="rounded-lg border border-gray-200/70 bg-white px-3 py-2"><dt class="text-[11px] text-gray-500">{{ $t("priceSimulation.before") }}</dt><dd class="mt-0.5 font-mono font-semibold text-gray-900">{{ formatPicoAmountString(result.subtotal_before_adjustment_picos, result.currency) }}</dd></div>
            <div v-if="result.subtotal_after_adjustment_picos !== null" class="rounded-lg border border-gray-200/70 bg-white px-3 py-2"><dt class="text-[11px] text-gray-500">{{ $t("priceSimulation.after") }}</dt><dd class="mt-0.5 font-mono font-semibold text-gray-900">{{ formatPicoAmountString(result.subtotal_after_adjustment_picos, result.currency) }}</dd></div>
            <div v-if="result.adjustment_factor_permille !== null" class="rounded-lg border border-gray-200/70 bg-white px-3 py-2"><dt class="text-[11px] text-gray-500">{{ $t("priceSimulation.adjustment") }}</dt><dd class="mt-0.5 font-mono text-gray-900">{{ formatRatioPercent(String(result.adjustment_factor_permille), '1000', 3) }}</dd></div>
            <div v-if="result.context.selected_profile" class="rounded-lg border border-gray-200/70 bg-white px-3 py-2"><dt class="text-[11px] text-gray-500">{{ $t("priceSimulation.priceProfile") }}</dt><dd class="mt-0.5 font-medium text-gray-900">{{ $t(`priceSimulation.profiles.${result.context.selected_profile}`) }}</dd></div>
            <div v-if="result.tier_basis_quantity !== null" class="rounded-lg border border-gray-200/70 bg-white px-3 py-2"><dt class="text-[11px] text-gray-500">{{ $t("priceSimulation.tierBasis") }}</dt><dd class="mt-0.5 font-mono text-gray-900">{{ result.tier_basis_quantity }}</dd></div>
            <div v-if="result.selected_tier_min_quantity !== null" class="rounded-lg border border-gray-200/70 bg-white px-3 py-2"><dt class="text-[11px] text-gray-500">{{ $t("priceSimulation.tierStart") }}</dt><dd class="mt-0.5 font-mono text-gray-900">{{ result.selected_tier_min_quantity }}</dd></div>
          </dl>
          <p v-if="result.context.schedule" class="text-xs text-gray-600">{{ $t("priceSimulation.scheduleResult") }}: {{ $t(`priceSimulation.scheduleReasons.${result.context.schedule.reason}`) }}</p>
          <div v-if="result.lines.length" class="app-scroll-x overflow-hidden rounded-lg border border-gray-200/80 bg-white">
            <Table><TableHeader><TableRow class="bg-gray-50/80 hover:bg-gray-50/80"><TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("priceSimulation.quantity") }}</TableHead><TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("priceSimulation.count") }}</TableHead><TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("priceSimulation.unit") }}</TableHead><TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("priceSimulation.rule") }}</TableHead><TableHead class="text-right text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("priceSimulation.amount") }}</TableHead></TableRow></TableHeader><TableBody><TableRow v-for="line in result.lines" :key="line.ordinal"><TableCell>{{ selectorLabelId(line.selector) ? $t(`rateCard.selectors.${selectorLabelId(line.selector)}`) : $t('priceSimulation.quantity') }}</TableCell><TableCell class="font-mono text-xs">{{ line.quantity }}</TableCell><TableCell class="whitespace-nowrap font-mono text-xs">{{ formatPicoAmountString(line.unit_amount_picos, result.currency) }}<span v-if="selectorLabelId(line.selector)"> / {{ quantityText(selectorLabelId(line.selector)!) }}</span></TableCell><TableCell class="text-xs text-gray-600">{{ $t(`priceSimulation.sources.${line.price_source}`) }}</TableCell><TableCell class="whitespace-nowrap text-right font-mono text-xs font-medium">{{ formatPicoAmountString(line.amount_picos, result.currency) }}</TableCell></TableRow></TableBody></Table>
          </div>
          <ul v-if="result.issues.length" class="space-y-1 text-xs text-gray-600"><li v-for="(issue, index) in result.issues" :key="index"><span v-if="issue.selector && selectorLabelId(issue.selector)">{{ $t(`rateCard.selectors.${selectorLabelId(issue.selector)}`) }}: </span>{{ $t(`priceSimulation.issues.${issue.code}`) }}</li></ul>
          <p class="text-xs text-gray-500">{{ $t("priceSimulation.resultHint") }}</p>
        </section>
      </div>
      <DialogFooter class="shrink-0 border-t border-gray-100 bg-gray-50/40 px-6 py-3.5">
        <Button variant="outline" @click="open = false">{{ $t("common.close") }}</Button>
        <Button :disabled="!canRun || busy" @click="run"><Loader2 v-if="busy" class="animate-spin" /><Calculator v-else />{{ $t("priceSimulation.run") }}</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
