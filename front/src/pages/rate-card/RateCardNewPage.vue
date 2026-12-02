<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { RouteName } from "@/router/route-names";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import { ArrowLeft, Calculator, Eye, Loader2, Save } from "lucide-vue-next";
import PriceSimulationDialog from "@/components/pricing/PriceSimulationDialog.vue";
import type { PriceSimulationTarget } from "@/services/priceSimulation";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { createRateCard } from "@/services/rateCards";
import type { BillingScene } from "@/services/types";
import { normalizeError } from "@/utils/error";
import RateCardVersionEditor from "./components/RateCardVersionEditor.vue";
import RateCardVersionPreview from "./components/RateCardVersionPreview.vue";
import {
  createRateCardCreateState,
  validateRateCardIdentity,
} from "./composables/rateCardCreateState";
import {
  buildPricingPayload,
  buildPricingStructure,
  createEmptyPricingEditor,
} from "./composables/pricingEditor";

const router = useRouter();
const { t } = useI18n();
const form = ref(createRateCardCreateState());
const editor = ref(createEmptyPricingEditor(form.value.scene));
const issues = ref<{ path: string; code: string; message: string }[]>([]);
const error = ref<string | null>(null);
const submitting = ref(false);
const previewOpen = ref(false);
const simulationOpen = ref(false);
const simulationTarget = computed<PriceSimulationTarget>(() => {
  const structure = buildPricingStructure(editor.value, form.value.scene);
  return { kind: "DRAFT", scene: form.value.scene, currency: form.value.currency, scheduleId: editor.value?.mode === "SCHEDULED" ? editor.value.scheduleId : null, pricing: structure.ok ? structure.pricing : null };
});
const previewPricing = ref<ReturnType<typeof buildPricingPayload> | null>(null);
const scenes: BillingScene[] = [
  "CONVERSATION",
  "IMAGE_GENERATION",
  "IMAGE_EDIT",
  "EMBEDDING",
  "RERANK",
  "COUNT_TOKENS",
  "HOSTED_IMAGE_TOOL",
];
const validation = computed(() => validateRateCardIdentity(form.value));

function changeScene(value: unknown): void {
  form.value.scene = String(value) as BillingScene;
  editor.value = createEmptyPricingEditor(form.value.scene);
  issues.value = [];
  previewOpen.value = false;
}
function preview(): void {
  const result = buildPricingPayload(editor.value, form.value.scene);
  previewPricing.value = result;
  issues.value = result.ok ? [] : result.issues;
  previewOpen.value = result.ok;
}
async function submit(): Promise<void> {
  if (!validation.value.valid || submitting.value) return;
  const result = buildPricingPayload(editor.value, form.value.scene);
  if (!result.ok) {
    issues.value = result.issues;
    return;
  }
  submitting.value = true;
  error.value = null;
  try {
    const created = await createRateCard({

      name: form.value.name.trim(),
      description: form.value.description.trim() || null,
      scene: form.value.scene,
      currency_code: form.value.currency,
      effective_from: result.effectiveFrom,
      schedule_id: result.scheduleId,
      pricing: result.pricing,
    });
    await router.replace({ name: RouteName.RateCardEdit, params: { id: created.id } });
  } catch (cause) {
    error.value = normalizeError(cause, t("rateCard.errors.create")).message;
  } finally {
    submitting.value = false;
  }
}
</script>

<template>
  <CrudPageLayout
    :title="$t('rateCardNewPage.title')"
    content-class="space-y-4"
  >
    <template #actions>
      <Button variant="outline" @click="router.push({ name: RouteName.RateCard })">
        <ArrowLeft class="h-4 w-4" />{{ $t("rateCardNewPage.back") }}
      </Button>
    </template>

    <section class="space-y-4 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
      <div class="flex items-center gap-1.5">
        <h2 class="text-sm font-semibold text-gray-900">{{ $t("common.basicInfo") }}</h2>
        <HelpHint :label="$t('common.details')" :content="$t('rateCard.identityImmutable')" />
      </div>
      <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
        <div>
          <Label for="rate-card-name" class="text-gray-700">
            {{ $t("rateCardNewPage.name") }}<span class="ml-0.5 text-red-500">*</span>
          </Label>
          <Input
            id="rate-card-name"
            v-model="form.name"
            class="mt-1.5"
            maxlength="120"
          />
        </div>
        <div>
          <Label for="rate-card-currency" class="text-gray-700">
            {{ $t("rateCardNewPage.currency") }}
          </Label>
          <Select v-model="form.currency">
            <SelectTrigger id="rate-card-currency" class="mt-1.5 w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="USD">USD</SelectItem>
              <SelectItem value="CNY">CNY</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div>
          <Label for="rate-card-scene" class="text-gray-700">{{ $t("rateCard.scene") }}</Label>
          <Select :model-value="form.scene" @update:model-value="changeScene">
            <SelectTrigger id="rate-card-scene" class="mt-1.5 w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem
                v-for="scene in scenes"
                :key="scene"
                :value="scene"
              >
                {{ $t(`modelCapabilities.items.${scene}.label`) }}
              </SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div>
          <Label for="rate-card-description" class="text-gray-700">
            {{ $t("rateCardNewPage.description") }}
          </Label>
          <Input
            id="rate-card-description"
            v-model="form.description"
            class="mt-1.5"
            maxlength="1000"
          />
        </div>
      </div>
    </section>

    <RateCardVersionEditor
      v-model="editor"
      :scene="form.scene"
      :currency="form.currency"
    />

    <div
      v-if="issues.length"
      role="alert"
      class="rounded-xl border border-red-200 bg-red-50/80 p-4 text-sm text-red-700"
    >
      <p class="font-semibold">
        {{ $t("rateCardEditPage.editor.validationTitle") }}
      </p>
      <ul class="mt-2 space-y-1 text-xs">
        <li v-for="issue in issues" :key="`${issue.path}:${issue.code}`">
          <span class="font-mono">{{ issue.path }}</span>: {{ issue.code === "schedule_required" ? $t("rateCardSchedule.scheduleRequired") : issue.message }}
        </li>
      </ul>
    </div>
    <p
      v-if="error"
      role="alert"
      class="rounded-xl border border-red-200 bg-red-50/80 p-4 text-sm text-red-700"
    >
      {{ error }}
    </p>
    <div class="flex flex-col gap-2 rounded-xl border border-gray-200/80 bg-white p-4 sm:flex-row sm:items-center sm:justify-end">
      <Button variant="outline" @click="simulationOpen = true">
        <Calculator class="h-4 w-4" />{{ $t("priceSimulation.run") }}
      </Button>
      <Button variant="outline" @click="preview">
        <Eye class="h-4 w-4" />{{ $t("rateCardNewPage.review") }}
      </Button>
      <Button :disabled="submitting || !validation.valid" @click="submit">
        <Loader2 v-if="submitting" class="h-4 w-4 animate-spin" />
        <Save v-else class="h-4 w-4" />{{ $t("rateCardNewPage.create") }}
      </Button>
    </div>
    <div
      v-if="previewOpen && previewPricing?.ok"
      class="rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5"
    >
      <RateCardVersionPreview
        data-rate-card-preview
        :pricing="previewPricing.pricing"
        :schedule-id="previewPricing.scheduleId"
        :currency="form.currency"
      />
    </div>
    <PriceSimulationDialog v-model:open="simulationOpen" :target="simulationTarget" />
  </CrudPageLayout>
</template>
