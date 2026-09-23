import { createApp, h, ref } from "vue";
import i18n from "@/i18n";
import PricingScheduleEditor from "@/pages/pricing-schedule/components/PricingScheduleEditor.vue";
import { createScheduleDraft } from "@/pages/pricing-schedule/composables/scheduleEditor";
import "@/style.css";

const draft = ref(createScheduleDraft());
draft.value.name = "Operations schedule";
draft.value.rules[0]!.name = "Business hours";
const editor = ref<InstanceType<typeof PricingScheduleEditor> | null>(null);
Object.assign(window, { __scheduleSmoke: { draft, editor } });
createApp({
  setup() {
    return () => h("div", { class: "mx-auto max-w-5xl px-3 py-6" }, [
      h(PricingScheduleEditor, {
        ref: editor,
        modelValue: draft.value,
        "onUpdate:modelValue": (value) => { draft.value = value; },
        preview: {
          schedule_id: null, version_id: null, local_datetime: "2026-12-31 10:00",
          timezone: "Asia/Shanghai", matched: true, reason: "INCLUDED_DATE", rule_keys: ["rule_1"],
        },
      }),
    ]);
  },
}).use(i18n).mount("#app");
