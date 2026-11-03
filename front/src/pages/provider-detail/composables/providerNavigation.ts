import { RouteName } from "../../../router/route-names.ts";
import { providerDetailId } from "./providerDetailState.ts";

export function providerEditReturnLocation(id: unknown, from: unknown) {
  const providerId = providerDetailId(id);
  return from === "detail" && providerId !== null
    ? { name: RouteName.ProviderDetail, params: { id: providerId } }
    : { name: RouteName.Provider };
}
export function providerDetailAnchor(hash: unknown): string | null {
  return typeof hash === "string" && ["#base", "#allowance", "#models", "#credentials", "#request-patch"].includes(hash)
    ? hash.slice(1) : null;
}
