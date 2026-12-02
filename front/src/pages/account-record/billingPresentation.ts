import type { SelfBillingOwner, SelfWalletPricing } from "../../services/types/selfRecords";
import type { SavedRequestCharge } from "../../services/types/recordBilling";
import { formatPicoAmountString } from "../../utils/exactAmounts.ts";
import { savedUsageRows } from "../record/composables/recordUsageCost.ts";
import { recordDecimalText } from "./recordState.ts";

export function personalBillingRows(owner: SelfBillingOwner, charge?: SavedRequestCharge | null) {
  return savedUsageRows(owner, charge).filter(row => row.measure !== "IMAGE"
    || (row.quantity !== null && /^\d+$/.test(row.quantity) && BigInt(row.quantity) > 0n));
}

/** Convert only with the saved source-to-wallet ratio; never read today's FX. */
export function walletPrice(amount: string | null, pricing: SelfWalletPricing | null): string | null {
  if (amount === null || !/^\d+$/.test(amount) || !pricing?.currency || !pricing.wallet_currency) return null;
  let picos = BigInt(amount);
  if (pricing.currency !== pricing.wallet_currency) {
    const ratio = pricing.fx;
    if (!ratio || !/^[1-9]\d*$/.test(ratio.numerator) || !/^[1-9]\d*$/.test(ratio.denominator)) return null;
    const numerator = BigInt(ratio.numerator), denominator = BigInt(ratio.denominator);
    picos = (picos * numerator * 2n + denominator) / (2n * denominator);
  }
  return recordDecimalText(formatPicoAmountString(picos.toString()));
}

export function hasPricingAdjustment(pricing: SelfWalletPricing | null): boolean {
  return pricing?.adjustment_factor_permille != null && pricing.adjustment_factor_permille !== 1_000;
}
