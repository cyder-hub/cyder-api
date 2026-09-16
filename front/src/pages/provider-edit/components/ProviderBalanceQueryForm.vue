<template>
  <section
    class="flex flex-col gap-4 border-t border-gray-100 pt-4"
    aria-labelledby="provider-balance-query-title"
  >
    <div
      class="flex items-center justify-between gap-4 rounded-lg border border-gray-200 bg-white p-3.5"
    >
      <div class="min-w-0">
        <Label
          id="provider-balance-query-title"
          for="provider_balance_query_enabled"
          class="cursor-pointer text-gray-900"
        >
          {{ $t("providerEditPage.balanceQuery.title") }}
        </Label>
        <p class="mt-1 text-xs leading-5 text-gray-500">
          {{ $t("providerEditPage.balanceQuery.description") }}
        </p>
      </div>
      <Switch
        id="provider_balance_query_enabled"
        :model-value="model.enabled"
        @update:model-value="setProviderBalanceQueryEnabled(model, $event)"
      />
    </div>

    <template v-if="model.enabled">
      <div class="flex min-h-5 items-center justify-between gap-3">
        <p v-if="optionsLoading" class="text-xs text-gray-500" role="status">
          {{ $t("providerEditPage.balanceQuery.optionsLoading") }}
        </p>
        <p v-else-if="optionsError" class="text-xs text-red-600" role="alert">
          {{ $t("providerEditPage.balanceQuery.optionsFailed") }}
        </p>
        <span v-else class="text-xs text-gray-500">
          {{ $t("providerEditPage.balanceQuery.saveOnlyHelp") }}
        </span>
        <Button
          v-if="optionsError"
          type="button"
          variant="outline"
          size="sm"
          @click="$emit('retry-options')"
        >
          {{ $t("common.retry") }}
        </Button>
      </div>

      <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
        <div class="flex flex-col gap-1.5 sm:col-span-2">
          <Label for="provider_balance_query_url" class="text-gray-700">
            {{ $t("providerEditPage.balanceQuery.url") }}
            <span class="ml-0.5 text-red-500">*</span>
          </Label>
          <Input
            id="provider_balance_query_url"
            v-model="model.url"
            class="font-mono text-sm"
            :aria-invalid="isInvalid('url')"
            autocomplete="off"
            spellcheck="false"
            :placeholder="$t('providerEditPage.balanceQuery.urlPlaceholder')"
          />
          <p class="text-xs leading-5 text-gray-500">
            {{ $t("providerEditPage.balanceQuery.urlHelp") }}
          </p>
        </div>

        <div class="flex flex-col gap-1.5">
          <Label for="provider_balance_query_auth" class="text-gray-700">
            {{ $t("providerEditPage.balanceQuery.authType") }}
            <span class="ml-0.5 text-red-500">*</span>
          </Label>
          <Select v-model="model.auth_type" :disabled="!optionsReady">
            <SelectTrigger
              id="provider_balance_query_auth"
              class="w-full"
              :aria-invalid="isInvalid('auth_type')"
            >
              <SelectValue
                :placeholder="$t('providerEditPage.balanceQuery.authTypePlaceholder')"
              />
            </SelectTrigger>
            <SelectContent>
              <SelectGroup>
                <SelectItem
                  v-for="authType in options?.auth_types ?? []"
                  :key="authType"
                  :value="authType"
                >
                  {{ authTypeLabel(authType) }}
                </SelectItem>
              </SelectGroup>
            </SelectContent>
          </Select>
        </div>

        <div class="flex flex-col gap-1.5">
          <Label for="provider_balance_query_currency" class="text-gray-700">
            {{ $t("providerEditPage.balanceQuery.currency") }}
            <span class="ml-0.5 text-red-500">*</span>
          </Label>
          <Select v-model="model.currency" :disabled="!optionsReady">
            <SelectTrigger
              id="provider_balance_query_currency"
              class="w-full"
              :aria-invalid="isInvalid('currency')"
            >
              <SelectValue
                :placeholder="$t('providerEditPage.balanceQuery.currencyPlaceholder')"
              />
            </SelectTrigger>
            <SelectContent>
              <SelectGroup>
                <SelectItem
                  v-for="currency in currencyOptions"
                  :key="currency"
                  :value="currency"
                >
                  {{ currency }}
                </SelectItem>
              </SelectGroup>
            </SelectContent>
          </Select>
        </div>

        <div
          class="flex items-center justify-between gap-4 rounded-lg border border-gray-200 p-3.5 sm:col-span-2"
        >
          <div>
            <Label
              for="provider_balance_query_proxy"
              class="cursor-pointer text-gray-700"
            >
              {{ $t("providerEditPage.balanceQuery.useProxy") }}
            </Label>
            <p class="mt-1 text-xs leading-5 text-gray-500">
              {{ $t("providerEditPage.balanceQuery.useProxyHelp") }}
            </p>
          </div>
          <Switch
            id="provider_balance_query_proxy"
            v-model="model.use_proxy"
          />
        </div>

        <div class="flex flex-col gap-1.5 sm:col-span-2">
          <Label for="provider_balance_query_expression" class="text-gray-700">
            {{ $t("providerEditPage.balanceQuery.expression") }}
            <span class="ml-0.5 text-red-500">*</span>
          </Label>
          <Textarea
            id="provider_balance_query_expression"
            v-model="model.expression"
            class="min-h-24 font-mono text-sm"
            :aria-invalid="isInvalid('expression')"
            autocomplete="off"
            spellcheck="false"
            :placeholder="$t('providerEditPage.balanceQuery.expressionPlaceholder')"
          />
          <p class="text-xs leading-5 text-gray-500">
            {{ $t("providerEditPage.balanceQuery.expressionHelp") }}
          </p>
        </div>
      </div>

      <p v-if="issueMessage" class="text-xs text-red-600" role="alert">
        {{ issueMessage }}
      </p>
      <p v-if="backendError" class="text-xs text-red-600" role="alert">
        {{ backendError }}
      </p>

      <div v-if="isDirty" class="flex justify-end">
        <Button type="button" variant="ghost" size="sm" @click="$emit('reset')">
          {{ $t("providerEditPage.balanceQuery.cancelChanges") }}
        </Button>
      </div>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import type {
  ProviderBalanceAuthType,
  ProviderBalanceQueryOptions,
} from "@/services/types";
import type {
  ProviderBalanceQueryFormState,
  ProviderBalanceQueryValidationField,
  ProviderBalanceQueryValidationIssue,
} from "../composables/providerEditState";
import {
  buildProviderBalanceQueryMutation,
  getProviderBalanceCurrencyOptions,
  setProviderBalanceQueryEnabled,
} from "../composables/providerEditState";

const props = defineProps<{
  options: ProviderBalanceQueryOptions | null;
  optionsLoading: boolean;
  optionsError: boolean;
  validationIssue: ProviderBalanceQueryValidationIssue | null;
  backendError: string | null;
}>();

defineEmits<{
  "retry-options": [];
  reset: [];
}>();

const model = defineModel<ProviderBalanceQueryFormState>({ required: true });
const { t: $t } = useI18n();

const currencyOptions = computed(() =>
  getProviderBalanceCurrencyOptions(props.options),
);
const optionsReady = computed(
  () =>
    !props.optionsLoading &&
    !props.optionsError &&
    !!props.options?.auth_types.length &&
    currencyOptions.value.length > 0,
);
const isDirty = computed(
  () => buildProviderBalanceQueryMutation(model.value) !== undefined,
);
const issueMessage = computed(() =>
  props.validationIssue
    ? $t(
        `providerEditPage.balanceQuery.validation.${props.validationIssue.code}`,
      )
    : "",
);

const isInvalid = (field: ProviderBalanceQueryValidationField) =>
  props.validationIssue?.field === field;
const authTypeLabel = (authType: ProviderBalanceAuthType) =>
  $t(`providerEditPage.balanceQuery.authTypes.${authType}`);
</script>
