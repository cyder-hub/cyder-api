import type {
  BillingMode,
  ModelBillingReadiness,
} from "@/services/types";

export const MODEL_BILLING_MODES: readonly BillingMode[] = ["FREE", "METERED"];

export interface ModelBillingReadinessView {
  labelKey: string;
  descriptionKey: string;
  className: string;
  needsRateCardAction: boolean;
}

export function buildModelBillingReadinessView(
  readiness: ModelBillingReadiness,
): ModelBillingReadinessView {
  switch (readiness) {
    case "FREE":
      return {
        labelKey: "modelBilling.readiness.FREE.label",
        descriptionKey: "modelBilling.readiness.FREE.description",
        className: "border-gray-300 bg-gray-50 text-gray-700",
        needsRateCardAction: false,
      };
    case "METERED_READY":
      return {
        labelKey: "modelBilling.readiness.METERED_READY.label",
        descriptionKey: "modelBilling.readiness.METERED_READY.description",
        className: "border-emerald-200 bg-emerald-50 text-emerald-700",
        needsRateCardAction: false,
      };
    case "RATE_CARD_NOT_READY":
      return {
        labelKey: "modelBilling.readiness.RATE_CARD_NOT_READY.label",
        descriptionKey:
          "modelBilling.readiness.RATE_CARD_NOT_READY.description",
        className: "border-amber-200 bg-amber-50 text-amber-700",
        needsRateCardAction: true,
      };
    case "FX_NOT_READY":
      return {
        labelKey: "modelBilling.readiness.FX_NOT_READY.label",
        descriptionKey: "modelBilling.readiness.FX_NOT_READY.description",
        className: "border-red-200 bg-red-50 text-red-700",
        needsRateCardAction: false,
      };
  }
}
