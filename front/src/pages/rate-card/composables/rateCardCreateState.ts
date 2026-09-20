import type { BillingScene } from "../../../services/types/index";

export interface RateCardCreateForm {
  name: string;
  description: string;
  scene: BillingScene;
  currency: "USD" | "CNY";
}

export interface RateCardIdentityValidation {
  name: "required" | "tooLong" | "control" | null;
  description: "tooLong" | null;
  valid: boolean;
}

export function createRateCardCreateState(): RateCardCreateForm {
  return { name: "", description: "", scene: "CONVERSATION", currency: "USD" };
}

export function validateRateCardIdentity(
  form: RateCardCreateForm,
): RateCardIdentityValidation {
  const name = form.name.trim();
  const nameError = !name
    ? "required"
    : [...name].length > 120
      ? "tooLong"
      : /\p{Cc}/u.test(name)
        ? "control"
        : null;
  const descriptionError =
    [...form.description].length > 1_000 ? "tooLong" : null;
  return {
    name: nameError,
    description: descriptionError,
    valid: !nameError && !descriptionError,
  };
}
