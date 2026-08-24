import type { PromotionDetail, PromotionSnapshot } from "@/services/types";
import { multiplierToDiscountPercent } from "@/utils/promotion";
import { formatUtcTimestamp } from "./promotionForm";

export function promotionTargetLabel(promotion: PromotionDetail): string {
  const summary = promotion.target_summary;
  if (summary.scope === "PROVIDER") {
    return summary.provider_name ?? summary.provider_key ?? `#${summary.provider_id}`;
  }
  return summary.model_name ?? `#${summary.model_id}`;
}

export function promotionSnapshotLabel(snapshot: PromotionSnapshot | null): string {
  if (!snapshot) return "—";
  const targetId =
    snapshot.target.scope === "PROVIDER"
      ? snapshot.target.provider_id
      : snapshot.target.model_id;
  return `${snapshot.target.scope} #${targetId} · ${multiplierToDiscountPercent(snapshot.multiplier)}%`;
}

export function promotionIntervalLabel(
  startsAt: number,
  endsAt: number | null,
  openEndedLabel = "open ended",
): string {
  return `${formatUtcTimestamp(startsAt)} → ${endsAt === null ? openEndedLabel : formatUtcTimestamp(endsAt)}`;
}
