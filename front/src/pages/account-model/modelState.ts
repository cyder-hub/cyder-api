import type { SelfModelRow, SelfScenePrice } from "@/services/types/selfModels";

/** The server has already removed unauthorized and closed entry names. */
export function callableNames(row: SelfModelRow): Array<{ kind: "direct" | "logical"; name: string }> {
  return [
    ...row.direct_names.map((name) => ({ kind: "direct" as const, name })),
    ...row.logical_names.map((name) => ({ kind: "logical" as const, name })),
  ];
}

export function priceState(scenes: Pick<SelfScenePrice, "status">[]): "FREE" | "METERED" | "PRICE_UNAVAILABLE" {
  if (scenes.some((scene) => scene.status === "PRICE_UNAVAILABLE")) return "PRICE_UNAVAILABLE";
  if (scenes.some((scene) => scene.status === "METERED")) return "METERED";
  return "FREE";
}

export function accountViewPreferenceKey(userId: number): string {
  return `cyder:self-model-view:${userId}`;
}

export function hasPriceDetails(row: SelfModelRow): boolean {
  return row.billing !== "FREE" && row.scenes.some((scene) => scene.status === "METERED");
}
