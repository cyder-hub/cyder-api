<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";

const { t } = useI18n();
</script>

<template>
  <section id="portable-config" data-testid="portable-config-settings" class="flex scroll-mt-6 min-w-0 flex-col gap-3.5 rounded-xl border border-gray-200/80 bg-white p-5 sm:p-6">
    <div>
      <h2 class="text-sm font-semibold text-gray-900">{{ t("portableConfigPage.title") }}</h2>
      <p id="portable-config-unavailable" class="mt-1 text-xs leading-5 text-gray-500">
        {{ t("portableConfigPage.unavailable") }}
      </p>
    </div>
    <div class="flex flex-col gap-2 border-t border-gray-100 pt-3.5 sm:flex-row">
      <Button variant="outline" size="sm" disabled aria-describedby="portable-config-unavailable">
        {{ t("portableConfigPage.export") }}
      </Button>
      <Button variant="outline" size="sm" disabled aria-describedby="portable-config-unavailable">
        {{ t("portableConfigPage.import") }}
      </Button>
    </div>
  </section>
</template>
