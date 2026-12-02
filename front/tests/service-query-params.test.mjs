import test from "node:test";
import assert from "node:assert/strict";

import {
  buildProviderRuntimeSnapshotQuery,
  buildRecordListQuery,
} from "../src/services/query.ts";

test("record list query supports typed filters and opaque keyset paging", () => {
  assert.equal(
    buildRecordListQuery({
      cursor: "opaque-cursor",
      limit: 25,
      operation: "CONVERSATION",
      known_token_lower_bound_min: "9007199254740993",
      error_code: "",
    }),
    "cursor=opaque-cursor&limit=25&operation=CONVERSATION&known_token_lower_bound_min=9007199254740993",
  );
});

test("provider runtime query keeps window, sort, and only enabled filters", () => {
  assert.equal(
    buildProviderRuntimeSnapshotQuery({
      window: "1h",
      status: "degraded",
      sort: "latency",
      direction: "desc",
      only_enabled: true,
      search: "",
    }),
    "window=1h&status=degraded&sort=latency&direction=desc&only_enabled=true",
  );
});

test("historical Key query keeps the full int64 ID without number conversion", () => {
  assert.equal(
    buildRecordListQuery({ api_key_id: "9223372036854775807", page: 1, page_size: 50 }),
    "api_key_id=9223372036854775807&page=1&page_size=50",
  );
});
