import test from "node:test";
import assert from "node:assert/strict";
import { providerEditReturnLocation, providerDetailAnchor } from "../src/pages/provider-detail/composables/providerNavigation.ts";
import { RouteName } from "../src/router/route-names.ts";

test("editor return accepts only the fixed marker and current valid Provider id", () => {
  assert.deepEqual(providerEditReturnLocation("42", "detail"), { name: RouteName.ProviderDetail, params: { id: 42 } });
  for (const from of [undefined, null, "", "https://evil.invalid/", "//evil.invalid/", "/app/admin/provider/7", "detail?provider=7", ["detail"], "DETAIL"])
    assert.deepEqual(providerEditReturnLocation("42", from), { name: RouteName.Provider });
  for (const id of [undefined, null, "0", "01", "-1", "1e3", "9007199254740993", ["42"], "42#credentials"])
    assert.deepEqual(providerEditReturnLocation(id, "detail"), { name: RouteName.Provider });
});
test("detail scrolling accepts exactly the five local sections", () => {
  for (const id of ["base", "allowance", "models", "credentials", "request-patch"]) assert.equal(providerDetailAnchor(`#${id}`), id);
  for (const hash of [undefined, null, "", "#", "credentials", "#credentials?key=1", "#credentials-42", "#%63redentials", "#constructor", "https://evil.invalid/#credentials", ["#base"]]) assert.equal(providerDetailAnchor(hash), null);
});
