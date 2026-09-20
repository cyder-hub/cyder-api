import type {
  BillingScene,
  ModelCapability,
  ModelBillingProfile,
  RateCardDetail,
} from "../../../services/types/index";

const CAPABILITY_SCENE: Partial<Record<ModelCapability, BillingScene>> = {
  CONVERSATION: "CONVERSATION",
  IMAGE_GENERATION: "IMAGE_GENERATION",
  IMAGE_EDIT: "IMAGE_EDIT",
  EMBEDDING: "EMBEDDING",
  RERANK: "RERANK",
  COUNT_TOKENS: "COUNT_TOKENS",
  HOSTED_IMAGE_TOOL: "HOSTED_IMAGE_TOOL",
};
export function billingScenesForCapabilities(
  capabilities: ModelCapability[],
): BillingScene[] {
  return [
    ...new Set(
      capabilities
        .map((capability) => CAPABILITY_SCENE[capability])
        .filter((scene): scene is BillingScene => Boolean(scene)),
    ),
  ];
}
export function compatibleRateCards(
  cards: RateCardDetail[],
  scene: BillingScene,
  query = "",
): RateCardDetail[] {
  const needle = query.trim().toLocaleLowerCase();
  return cards.filter(
    (card) =>
      card.scene === scene &&
      card.archived_at === null &&
      (!needle || card.name.toLocaleLowerCase().includes(needle)),
  );
}
export function profileForScene(
  profiles: ModelBillingProfile[],
  scene: BillingScene,
): ModelBillingProfile | null {
  return profiles.find((profile) => profile.scene === scene) ?? null;
}
