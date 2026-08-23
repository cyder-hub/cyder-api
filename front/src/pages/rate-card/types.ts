export const CREATE_RATE_CARD_CURRENCIES = [
  { value: "CNY", label: "CNY" },
  { value: "USD", label: "USD" },
] as const;

export type CreateRateCardCurrency =
  (typeof CREATE_RATE_CARD_CURRENCIES)[number]["value"];

export function isCreateRateCardCurrency(
  value: string,
): value is CreateRateCardCurrency {
  return CREATE_RATE_CARD_CURRENCIES.some((option) => option.value === value);
}

export function displayCurrencyCode(value: string): string {
  return value;
}
