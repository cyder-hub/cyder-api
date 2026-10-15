import test from "node:test";
import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
const read=path=>readFile(new URL(path,import.meta.url),"utf8");
test("the retired V2 transition scan has no browser route, entry or permission", async()=>{
 const [router,page,permissions]=await Promise.all([read("../src/router/index.ts"),read("../src/pages/rate-card/RateCardPage.vue"),read("../src/router/management-permissions.ts")]);
 for(const source of [router,page,permissions])assert.doesNotMatch(source,/LegacyScheduleCheck|legacy-schedule-check/);
});
test("the retired transition scan has no production HTTP command or permission",async()=>{
 const [api,server,permissions]=await Promise.all([read("../src/services/rateCards.ts"),read("../../server/src/controller/rate_card.rs"),read("../../server/src/controller/management_permissions.rs")]);
 assert.doesNotMatch(api,/LegacyScheduleCheck|legacy-schedule-check/);
 assert.doesNotMatch(server.split("#[cfg(test)]")[0],/legacy_schedule_check|legacy-schedule-check/);
 assert.doesNotMatch(permissions,/legacy-schedule-check/);
});
test("legacy graph readers remain explicit historical fixtures, never Current fallback",async()=>{
 const [lib,current]=await Promise.all([read("../../crates/database/src/lib.rs"),read("../../crates/database/src/catalog_v2/rate_card_json.rs")]);
 assert.match(lib,/#\[cfg\(any\(test, feature = "test-support"\)\)\]\npub mod legacy_schedule_check/);
 assert.doesNotMatch(current,/rate_price_profile|rate_schedule_window|rate_card_schedule_ref|version_no/);
});
