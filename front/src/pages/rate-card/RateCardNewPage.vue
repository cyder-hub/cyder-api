<script setup lang="ts">
import { computed, reactive } from "vue";
import { useRouter } from "vue-router";
import { ArrowLeft, Loader2, Save } from "lucide-vue-next";

import PageHeader from "@/components/PageHeader.vue";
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
import {
  createRateCardCreateController,
  createRateCardCreateState,
  validateRateCardIdentity,
} from "./composables/rateCardCreateState";
import {
  CREATE_RATE_CARD_CURRENCIES,
} from "./types";

const router = useRouter();
const state = reactive(createRateCardCreateState());
const controller = createRateCardCreateController(
  createRateCard,
  (id) => router.push({ name: "RateCardEdit", params: { id } }),
  state,
);
const validation = computed(() => validateRateCardIdentity(state.form));
const nameError = computed(() => validation.value.name);
const descriptionError = computed(() => validation.value.description);
const canSubmit = computed(
  () => !state.submitting && validation.value.valid,
);

async function submit(): Promise<void> {
  await controller.submit();
}
</script>

<template>
  <div class="app-page">
    <div class="app-page-shell max-w-4xl">
      <PageHeader :title="$t('rateCardNewPage.title')">
        <template #actions>
          <Button variant="outline" class="w-full sm:w-auto" @click="router.push({ name: 'RateCard' })">
            <ArrowLeft class="h-4 w-4" />
            {{ $t("rateCardNewPage.back") }}
          </Button>
        </template>
      </PageHeader>

      <form class="app-section space-y-5" @submit.prevent="submit">
        <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-6">
          <div class="max-w-2xl space-y-5">
            <div>
              <h2 class="text-sm font-semibold text-gray-900">{{ $t("rateCardNewPage.identityTitle") }}</h2>
              <p class="mt-1 text-sm text-gray-500">{{ $t("rateCardNewPage.identityHint") }}</p>
            </div>
            <div>
              <Label for="rate-card-name">{{ $t("rateCardNewPage.name") }}</Label>
              <Input id="rate-card-name" v-model="state.form.name" class="mt-1.5" maxlength="120" autofocus :aria-invalid="Boolean(nameError)" />
              <p v-if="nameError" class="mt-1.5 text-xs text-red-600">
                {{ $t(`rateCardNewPage.validation.name.${nameError}`) }}
              </p>
            </div>
            <div>
              <Label for="rate-card-description">{{ $t("rateCardNewPage.description") }}</Label>
              <textarea
                id="rate-card-description"
                v-model="state.form.description"
                rows="4"
                maxlength="1000"
                class="mt-1.5 w-full rounded-md border border-gray-200 bg-white px-3 py-2 text-sm outline-none focus:border-gray-400 focus:ring-2 focus:ring-gray-100"
                :aria-invalid="Boolean(descriptionError)"
              />
              <p class="mt-1.5 text-xs text-gray-500">{{ state.form.description.length }} / 1000</p>
            </div>
            <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <div>
                <Label for="new-rate-card-model-kind">{{ $t("rateCardNewPage.modelKind") }}</Label>
                <Select v-model="state.form.modelKind">
                  <SelectTrigger id="new-rate-card-model-kind" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
                  <SelectContent>
                    <SelectItem value="CHAT">CHAT</SelectItem>
                    <SelectItem value="EMBEDDING">EMBEDDING</SelectItem>
                    <SelectItem value="RERANK">RERANK</SelectItem>
                  </SelectContent>
                </Select>
              </div>
              <div>
                <Label for="new-rate-card-currency">{{ $t("rateCardNewPage.currency") }}</Label>
                <Select v-model="state.form.currency">
                  <SelectTrigger id="new-rate-card-currency" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
                  <SelectContent>
                    <SelectItem v-for="option in CREATE_RATE_CARD_CURRENCIES" :key="option.value" :value="option.value">
                      {{ option.label }}
                    </SelectItem>
                  </SelectContent>
                </Select>
              </div>
            </div>
            <p class="rounded-lg border border-gray-200 bg-gray-50 px-3 py-2 text-xs leading-5 text-gray-600">
              {{ $t("rateCardNewPage.immutableHint") }}
            </p>
          </div>
        </section>

        <div v-if="state.error" role="alert" class="rounded-xl border border-red-200 bg-red-50 px-4 py-3 text-sm text-red-700">
          {{ state.error }}
        </div>

        <div class="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <Button type="button" variant="outline" :disabled="state.submitting" @click="router.push({ name: 'RateCard' })">
            {{ $t("common.cancel") }}
          </Button>
          <Button type="submit" :disabled="!canSubmit">
            <Loader2 v-if="state.submitting" class="h-4 w-4 animate-spin" />
            <Save v-else class="h-4 w-4" />
            {{ state.submitting ? $t("common.saving") : $t("rateCardNewPage.create") }}
          </Button>
        </div>
      </form>
    </div>
  </div>
</template>
