import type { WalletMode, ModelSummaryItem } from "@/services/types";
import { includesCost, requiresWallet } from "../../../utils/accounting.ts";

export interface ModelRateCardBinding {
  scene: string;
  rateCardId: number;
  /** Resolved Rate Card name; null when the list has not been loaded. */
  name: string | null;
}

export interface ModelBillingView {
  /** Existing internal wallet summary for list badges. */
  mode: WalletMode;
  costPolicy: "INCLUDED" | "EXCLUDED" | "MIXED" | "NONE";
  /** Distinct bound Rate Card names, in billing-profile order. */
  rateCardNames: string[];
  /** Every bound Rate Card, including scenes that share one card. */
  bindings: ModelRateCardBinding[];
  /** METERED scenes that still have no bound Rate Card. */
  unboundScenes: string[];
}

type WalletModel = Pick<ModelSummaryItem, "billing_profiles">;

export function buildModelBillingView(
  model: WalletModel,
  rateCardNameById: Map<number, string>,
): ModelBillingView {
  const profiles = model.billing_profiles ?? [];
  const includedCount = profiles.filter((profile) => includesCost(profile.accounting_mode)).length;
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
    mode: profiles.some((profile) => requiresWallet(profile.accounting_mode))
      ? "METERED"
      : "FREE",
    costPolicy: profiles.length === 0
      ? "NONE"
      : includedCount === profiles.length
        ? "INCLUDED"
        : includedCount === 0
          ? "EXCLUDED"
          : "MIXED",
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
        (profile) => requiresWallet(profile.accounting_mode) && profile.rate_card_id == null,
      )
      .map((profile) => profile.scene),
  };
}
