import type {
  BillingScene,
  RateCardListQuery,
} from "../../../services/types/index";
export type RateCardRouteQuery = Record<
  string,
  string | string[] | null | undefined
>;
const SCENES = new Set<BillingScene>([
  "CONVERSATION",
  "IMAGE_GENERATION",
  "IMAGE_EDIT",
  "EMBEDDING",
  "RERANK",
  "COUNT_TOKENS",
  "HOSTED_IMAGE_TOOL",
]);
const one = (value: unknown): string | undefined =>
  Array.isArray(value)
    ? String(value[0] ?? "") || undefined
    : typeof value === "string"
      ? value || undefined
      : undefined;
export function parseRateCardRouteQuery(
  query: RateCardRouteQuery,
): RateCardListQuery {
  const scene = one(query.scene);
  return {
    ...(one(query.name)?.trim() ? { name: one(query.name)!.trim() } : {}),
    ...(scene && SCENES.has(scene as BillingScene)
      ? { scene: scene as BillingScene }
      : {}),
    ...(one(query.currency)?.trim()
      ? { currency: one(query.currency)!.trim().toUpperCase() }
      : {}),
  };
}
export function buildRateCardRouteQuery(
  filters: RateCardListQuery,
): Record<string, string> {
  return Object.fromEntries(
    Object.entries(filters)
      .filter(([, value]) => value !== undefined && value !== "")
      .map(([key, value]) => [key, String(value)]),
  );
}
