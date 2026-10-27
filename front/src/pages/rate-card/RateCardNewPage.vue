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
  buildPricingV5Payload,
  buildPricingV5Structure,
  createEmptyPricingV5Editor,
} from "./composables/pricingProfileV5Editor";

const router = useRouter();
const { t } = useI18n();
const form = ref(createRateCardCreateState());
const editor = ref(createEmptyPricingV5Editor(form.value.scene));
const issues = ref<{ path: string; code: string; message: string }[]>([]);
const error = ref<string | null>(null);
const submitting = ref(false);
const previewOpen = ref(false);
const simulationOpen = ref(false);
const simulationTarget = computed<PriceSimulationTarget>(() => {
  const structure = buildPricingV5Structure(editor.value, form.value.scene);
  return { kind: "DRAFT", scene: form.value.scene, currency: form.value.currency, scheduleId: editor.value?.mode === "SCHEDULED" ? editor.value.scheduleId : null, pricing: structure.ok ? structure.pricing : null };
});
const previewPricing = ref<ReturnType<typeof buildPricingV5Payload> | null>(null);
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
  editor.value = createEmptyPricingV5Editor(form.value.scene);
  issues.value = [];
  previewOpen.value = false;
}
function preview(): void {
  const result = buildPricingV5Payload(editor.value, form.value.scene);
  previewPricing.value = result;
  issues.value = result.ok ? [] : result.issues;
  previewOpen.value = result.ok;
}
async function submit(): Promise<void> {
  if (!validation.value.valid || submitting.value) return;
  const result = buildPricingV5Payload(editor.value, form.value.scene);
  if (!result.ok) {
    issues.value = result.issues;
    return;
  }
  submitting.value = true;
  error.value = null;
  try {
    const created = await createRateCard({
      pricing_schema_version: 5,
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
    error.value = normalizeError(cause, t("rateCardV2.errors.create")).message;
  } finally {
    submitting.value = false;
  }
}
</script>

<template>
  <CrudPageLayout
    :title="$t('rateCardNewPage.title')"
    content-class="space-y-5"
  >
    <template #actions
      ><Button variant="outline" @click="router.push({ name: RouteName.RateCard })"
        ><ArrowLeft />{{ $t("rateCardNewPage.back") }}</Button
      ></template
    >
    <section class="border-b border-gray-100 pb-5">
      <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
        <div>
          <Label for="rate-card-name">{{ $t("rateCardNewPage.name") }}</Label
          ><Input
            id="rate-card-name"
            v-model="form.name"
            class="mt-1.5"
            maxlength="120"
          />
        </div>
        <div>
          <Label for="rate-card-currency">{{
            $t("rateCardNewPage.currency")
          }}</Label
          ><Select v-model="form.currency"
            ><SelectTrigger id="rate-card-currency" class="mt-1.5 w-full"
              ><SelectValue /></SelectTrigger
            ><SelectContent
              ><SelectItem value="USD">USD</SelectItem
              ><SelectItem value="CNY">CNY</SelectItem></SelectContent
            ></Select
          >
        </div>
        <div>
          <Label for="rate-card-scene">{{ $t("rateCardV2.scene") }}</Label
          ><Select :model-value="form.scene" @update:model-value="changeScene"
            ><SelectTrigger id="rate-card-scene" class="mt-1.5 w-full"
              ><SelectValue /></SelectTrigger
            ><SelectContent
              ><SelectItem
                v-for="scene in scenes"
                :key="scene"
                :value="scene"
                >{{ $t(`modelCapabilities.items.${scene}.label`) }}</SelectItem
              ></SelectContent
            ></Select
          >
        </div>
        <div>
          <Label for="rate-card-description">{{
            $t("rateCardNewPage.description")
          }}</Label
          ><Input
            id="rate-card-description"
            v-model="form.description"
            class="mt-1.5"
            maxlength="1000"
          />
        </div>
      </div>
      <HelpHint :label="$t('common.details')" :content="$t('rateCardV2.identityImmutable')" />
    </section>

    <RateCardVersionEditor
      v-model="editor"
      :scene="form.scene"
      :currency="form.currency"
    />

    <div
      v-if="issues.length"
      role="alert"
      class="rounded-lg border border-red-200 bg-red-50 p-4 text-sm text-red-700"
    >
      <p class="font-semibold">
        {{ $t("rateCardEditPage.editor.validationTitle") }}
      </p>
      <ul class="mt-2 space-y-1">
        <li v-for="issue in issues" :key="`${issue.path}:${issue.code}`">
          <span class="font-mono">{{ issue.path }}</span
          >: {{ issue.code === "schedule_required" ? $t("rateCardV3.scheduleRequired") : issue.message }}
        </li>
      </ul>
    </div>
    <p
      v-if="error"
      role="alert"
      class="rounded-lg border border-red-200 bg-red-50 p-4 text-sm text-red-700"
    >
      {{ error }}
    </p>
    <div class="flex flex-col gap-2 sm:flex-row sm:justify-end">
      <Button variant="outline" @click="simulationOpen = true"><Calculator />{{ $t("priceSimulation.run") }}</Button>
      <Button variant="outline" @click="preview"
        ><Eye />{{ $t("rateCardNewPage.review") }}</Button
      ><Button :disabled="submitting || !validation.valid" @click="submit"
        ><Loader2 v-if="submitting" class="animate-spin" /><Save v-else />{{
          $t("rateCardNewPage.create")
        }}</Button
      >
    </div>
    <RateCardVersionPreview
      v-if="previewOpen && previewPricing?.ok"
      data-rate-card-preview
      :pricing="previewPricing.pricing"
      :schedule-id="previewPricing.scheduleId"
      :currency="form.currency"
    />
    <PriceSimulationDialog v-model:open="simulationOpen" :target="simulationTarget" />
  </CrudPageLayout>
</template>
