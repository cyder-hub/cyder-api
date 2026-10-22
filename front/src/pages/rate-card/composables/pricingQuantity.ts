import { useI18n } from "vue-i18n";
import { formatNumberValue } from "@/utils/number";

/**
 * Renders the fixed pricing quantity that every selector quotes against:
 * request count is always priced per request, token selectors per million
 * tokens, image selectors per image.
 */
export function usePricingQuantityText(): (selectorId: string) => string {
  const { t } = useI18n();
  return (selectorId: string): string => {
    const quantity = formatNumberValue(selectorId.startsWith("token_") ? 1_000_000 : 1);
    return t(selectorId === "request" ? "rateCardV2.perRequest" : selectorId.startsWith("token_") ? "rateCardV2.perTokens" : "rateCardV2.perImages", { quantity });
  };
}
