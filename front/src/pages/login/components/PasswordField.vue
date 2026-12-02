<template>
  <div class="space-y-2">
    <Label class="block text-sm font-medium text-gray-700">{{ label }}</Label>
    <div class="relative">
      <Input
        v-model="model"
        :disabled="disabled"
        :type="showPassword ? 'text' : 'password'"
        required
        autocomplete="current-password"
        :placeholder="placeholder"
        class="w-full pr-11"
      />
      <Button
        type="button"
        variant="ghost"
        size="icon"
        class="absolute inset-y-0 right-0 h-full rounded-l-none text-gray-400 hover:text-gray-700"
        :aria-label="$t(showPassword ? 'authPassword.hide' : 'authPassword.show')"
        @click="showPassword = !showPassword"
      >
        <EyeOff v-if="showPassword" class="h-4 w-4" />
        <Eye v-else class="h-4 w-4" />
      </Button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref } from "vue";
import { Eye, EyeOff } from "lucide-vue-next";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Button } from "@/components/ui/button";

defineProps<{
  label: string;
  placeholder: string;
  disabled: boolean;
}>();

const model = defineModel<string>({ required: true });
const showPassword = ref(false);
</script>
