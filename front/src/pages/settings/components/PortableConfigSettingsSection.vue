<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";

const { t } = useI18n();
</script>

<template>
  <section id="portable-config" data-testid="portable-config-settings" class="flex min-w-0 flex-col gap-4">
    <h2 class="text-base font-semibold">{{ t("portableConfigPage.title") }}</h2>
    <p id="portable-config-unavailable" class="text-sm text-muted-foreground">
      {{ t("portableConfigPage.unavailable") }}
    </p>
    <div class="flex flex-col gap-2 sm:flex-row">
      <Button variant="outline" disabled aria-describedby="portable-config-unavailable">
        {{ t("portableConfigPage.export") }}
      </Button>
      <Button variant="outline" disabled aria-describedby="portable-config-unavailable">
        {{ t("portableConfigPage.import") }}
      </Button>
    </div>
  </section>
</template>
