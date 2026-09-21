import { useI18n } from "vue-i18n";
import { formatNumberValue } from "@/utils/number";

/**
 * Renders the fixed pricing quantity that every selector quotes against:
 * request count is always priced per request, token selectors per million
 * tokens, image selectors per image.
 */
export function usePricingQuantityText(): (
  selectorId: string,
  quantity: number,
) => string {
  const { t } = useI18n();
  return (selectorId: string, quantity: number): string => {
    const value = formatNumberValue(quantity);
    if (selectorId === "request") {
      return t("rateCardV2.perRequest", { quantity: value });
    }
    return selectorId.startsWith("token_")
      ? t("rateCardV2.perTokens", { quantity: value })
      : t("rateCardV2.perImages", { quantity: value });
  };
}
