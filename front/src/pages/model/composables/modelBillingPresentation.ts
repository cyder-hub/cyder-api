import type { BillingMode, ModelSummaryItem } from "@/services/types";

export interface ModelRateCardBinding {
  scene: string;
  rateCardId: number;
  /** Resolved Rate Card name; null when the list has not been loaded. */
  name: string | null;
}

export interface ModelBillingView {
  /** METERED as soon as one scene charges; FREE only when every scene is free. */
  mode: BillingMode;
  /** Distinct bound Rate Card names, in billing-profile order. */
  rateCardNames: string[];
  /** Every bound Rate Card, including scenes that share one card. */
  bindings: ModelRateCardBinding[];
  /** METERED scenes that still have no bound Rate Card. */
  unboundScenes: string[];
}

type BillingModel = Pick<ModelSummaryItem, "billing_profiles">;

export function buildModelBillingView(
  model: BillingModel,
  rateCardNameById: Map<number, string>,
): ModelBillingView {
  const profiles = model.billing_profiles ?? [];
  const bindings = profiles.flatMap((profile) =>
    profile.rate_card_id == null
      ? []
      : [
          {
            scene: profile.scene,
            rateCardId: profile.rate_card_id,
            name: rateCardNameById.get(profile.rate_card_id) ?? null,
          },
        ],
  );
  return {
    mode: profiles.some((profile) => profile.mode === "METERED")
      ? "METERED"
      : "FREE",
    rateCardNames: [
      ...new Set(
        bindings.map(
          (binding) => binding.name ?? `#${binding.rateCardId}`,
        ),
      ),
    ],
    bindings,
    unboundScenes: profiles
      .filter(
        (profile) => profile.mode === "METERED" && profile.rate_card_id == null,
      )
      .map((profile) => profile.scene),
  };
}
