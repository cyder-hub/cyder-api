import type {
  CreateRateCardPayload,
  ModelKind,
  RateCardDetail,
} from "../../../services/types/index";
import type { CreateRateCardCurrency } from "../types.ts";
import { normalizeRateCardError } from "./rateCardErrors.ts";

export interface RateCardCreateForm {
  name: string;
  description: string;
  modelKind: ModelKind;
  currency: CreateRateCardCurrency;
}

export interface RateCardCreateState {
  form: RateCardCreateForm;
  submitting: boolean;
  error: string | null;
}

export interface RateCardIdentityValidation {
  name: "required" | "tooLong" | "control" | null;
  description: "tooLong" | null;
  valid: boolean;
}

export function createRateCardCreateState(): RateCardCreateState {
  return {
    form: {
      name: "",
      description: "",
      modelKind: "CHAT",
      currency: "USD",
    },
    submitting: false,
    error: null,
  };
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

export function createRateCardCreateController(
  create: (payload: CreateRateCardPayload) => Promise<RateCardDetail>,
  navigate: (id: number) => Promise<unknown> | unknown,
  state: RateCardCreateState = createRateCardCreateState(),
) {
  const submit = async (): Promise<RateCardDetail | null> => {
    if (state.submitting || !validateRateCardIdentity(state.form).valid) return null;
    state.submitting = true;
    state.error = null;
    try {
      const created = await create({
        name: state.form.name,
        description: state.form.description.trim() || null,
        model_kind: state.form.modelKind,
        currency_code: state.form.currency,
      });
      await navigate(created.id);
      return created;
    } catch (error) {
      state.error = normalizeRateCardError(error).message;
      return null;
    } finally {
      state.submitting = false;
    }
  };

  return { state, submit };
}
