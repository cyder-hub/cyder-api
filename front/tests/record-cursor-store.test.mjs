import test from "node:test";
import assert from "node:assert/strict";
import { effectScope } from "vue";
import { createPinia, setActivePinia } from "pinia";

import { useRequestRecordStore } from "../src/store/requestRecordStore.ts";
import { DEFAULT_RECORD_FILTERS, buildRecordListParams, mergeRecordFiltersIntoQuery, parseRecordRouteState, recordListRouteMatches } from "../src/pages/record/composables/useRecordQuery.ts";
import { useRecordList } from "../src/pages/record/composables/useRecordList.ts";

const item = (request_id) => ({ identity: { request_id } });

test("operations drilldown keeps the same component, parent and historical group conditions through URL reload", () => {
  const route = { view:"COMPONENT", grouping:"LOGICAL", group_kind:"PHYSICAL_DIRECT", primary_model_id:"9007199254740993", api_key_id:"9223372036854775807", provider_id:"9007199254740995", model_id:"9007199254740997", user_id:"9007199254740999", response_mode:"STREAMING", source:"FORMAL_DIAGNOSTIC", failure_category:"UPSTREAM_TIMEOUT", received_at_from:"1000", received_at_to:"2000" };
  const filters = parseRecordRouteState(route).filters;
  const query = mergeRecordFiltersIntoQuery({}, filters);
  assert.deepEqual(parseRecordRouteState(query).filters, filters);
  assert.equal(recordListRouteMatches(query, filters), true);
  const params = buildRecordListParams(filters);
  for (const [key,value] of Object.entries(route)) assert.equal(String(params[key]),value,key);
  assert.equal(params.group_id,undefined);
  const exactGroup = parseRecordRouteState({view:"REQUEST",grouping:"PHYSICAL",group_kind:"PHYSICAL",group_id:"9223372036854775807"}).filters;
  assert.equal(buildRecordListParams(exactGroup).group_id,"9223372036854775807");
  const invalid = parseRecordRouteState({view:"TOOL",grouping:"USER",group_kind:"FREE",group_id:"01",primary_model_id:"1e3",source:"LIVE",response_mode:"UNKNOWN",failure_category:"SECRET"}).filters;
  for (const key of ["view","grouping","group_kind","source","response_mode","failure_category"]) assert.equal(invalid[key],"ALL");
  assert.equal(invalid.group_id,""); assert.equal(invalid.primary_model_id,"");
});

test("historical Key route state remains an independent exact ID condition", () => {
  assert.equal(parseRecordRouteState({ api_key_id: "91" }).filters.user_id, "");
  assert.equal(parseRecordRouteState({ user_id: "11", api_key_id: "91" }).filters.user_id, "11");
  assert.equal(recordListRouteMatches({ api_key_id: "91" }, DEFAULT_RECORD_FILTERS), false);
  assert.equal(mergeRecordFiltersIntoQuery({ api_key_id: "91" }, DEFAULT_RECORD_FILTERS).api_key_id, undefined);
  const filters = parseRecordRouteState({ api_key_id: "9007199254740993", user_id: "11" }).filters;
  assert.equal(filters.api_key_id, "9007199254740993");
  assert.equal(buildRecordListParams(filters).api_key_id, "9007199254740993");
  const query = mergeRecordFiltersIntoQuery({}, filters);
  assert.equal(query.api_key_id, "9007199254740993");
  assert.equal(recordListRouteMatches(query, filters), true);
  assert.equal(buildRecordListParams(parseRecordRouteState({ api_key_id: "9223372036854775807" }).filters).api_key_id, "9223372036854775807");
  for (const id of ["0", "-1", "01", "1.5", "1e3", "9223372036854775808"]) {
    assert.equal(parseRecordRouteState({ api_key_id: id }).filters.api_key_id, "", id);
  }
});

test("RequestRecord store accepts stable numbered pages and retains scroll", () => {
  setActivePinia(createPinia());
  const store = useRequestRecordStore();
  store.startQuery(DEFAULT_RECORD_FILTERS, "", 50, "signature-a");
  store.acceptNumberedPage({
    items: [item("a")],
    next_cursor: null,
    page: 1,
    page_size: 50,
    total: 120,
    snapshot_at: 1234,
  });
  store.rememberScroll(640);
  store.acceptNumberedPage({
    items: [item("b")],
    next_cursor: null,
    page: 2,
    page_size: 50,
    total: 120,
    snapshot_at: 1234,
  });

  assert.deepEqual(store.items.map((entry) => entry.identity.request_id), ["b"]);
  assert.equal(store.page, 2);
  assert.equal(store.total, 120);
  assert.equal(store.snapshotAt, 1234);
  assert.equal(store.scrollPosition, 640);
});

test("filter changes clear the previous numbered snapshot and cached rows", () => {
  setActivePinia(createPinia());
  const store = useRequestRecordStore();
  store.startQuery(DEFAULT_RECORD_FILTERS, "cursor-old", 50, "old");
  store.acceptNumberedPage({ items: [item("old")], next_cursor: null, page: 3, page_size: 50, total: 130, snapshot_at: 9000 });

  const filters = { ...DEFAULT_RECORD_FILTERS, status: "ERROR" };
  store.startQuery(filters, "", 50, "new");
  assert.deepEqual(store.items, []);
  assert.deepEqual(store.cursorChain, []);
  assert.equal(store.nextCursor, null);
  assert.equal(store.page, 1);
  assert.equal(store.total, 0);
  assert.equal(store.snapshotAt, null);
  assert.equal(store.scrollPosition, 0);
});

test("numbered page navigation reuses the server snapshot and active filters", async () => {
  setActivePinia(createPinia());
  const calls = [];
  const list = useRecordList((key) => key, {
    async getRequestRecordList(params) {
      calls.push(params);
      return {
        items: [item(`page-${params.page}`)],
        next_cursor: null,
        page: params.page,
        page_size: params.page_size,
        total: 75,
        snapshot_at: 5678,
      };
    },
  });
  const filters = { ...DEFAULT_RECORD_FILTERS, status: "ERROR", user_id: "9" };

  await list.loadFirst(filters, "", 50);
  await list.loadPage(2);

  assert.equal(calls.length, 2);
  assert.deepEqual(
    calls.map(({ page, page_size, snapshot_at, status, user_id }) => ({
      page,
      page_size,
      snapshot_at,
      status,
      user_id,
    })),
    [
      { page: 1, page_size: 50, snapshot_at: undefined, status: "ERROR", user_id: 9 },
      { page: 2, page_size: 50, snapshot_at: 5678, status: "ERROR", user_id: 9 },
    ],
  );
  assert.equal(list.currentPage.value, 2);
  assert.equal(list.total.value, 75);
});


test("request and response transform status filters remain independent through URL, query and cache", () => {
  const statuses = ["ALL", "NOT_EXECUTED", "PASSTHROUGH", "CONVERTED", "LOSSY", "REJECTED", "ERROR", "UNKNOWN"];
  const signatures = new Set();
  for (const request of statuses) for (const response of statuses) {
    const route = { request_transform_status:request, response_transform_status:response, request_source:"ADMIN_DIAGNOSTIC", request_id:"selected", record_tab:"diagnostics" };
    const parsed = parseRecordRouteState(route);
    const filters = parsed.filters;
    assert.equal(filters.request_transform_status,request);
    assert.equal(filters.response_transform_status,response);
    const query = mergeRecordFiltersIntoQuery(route,filters);
    assert.deepEqual(parseRecordRouteState(query).filters,filters);
    assert.equal(query.request_id,"selected");
    assert.equal(query.record_tab,"diagnostics");
    const params = buildRecordListParams(filters,"",2,3,123);
    assert.equal(params.request_transform_status,request==="ALL"?undefined:request);
    assert.equal(params.response_transform_status,response==="ALL"?undefined:response);
    assert.equal(params.page,3);assert.equal(params.page_size,2);assert.equal(params.snapshot_at,123);
    assert.equal(recordListRouteMatches(query,filters),true);
    signatures.add(JSON.stringify(params));
  }
  assert.equal(signatures.size,64);
  for (const value of ["LOSSLESS","ANY","lossy","SECRET"]) {
    const parsed = parseRecordRouteState({request_transform_status:value,response_transform_status:value});
    assert.equal(parsed.filters.request_transform_status,"ALL");
    assert.equal(parsed.filters.response_transform_status,"ALL");
  }
  const retired = parseRecordRouteState({transform_status:"LOSSY"});
  assert.equal(retired.filters.request_transform_status,"ALL");
  assert.equal(retired.filters.response_transform_status,"ALL");
});


test("leaving the record scope aborts pending HTTP and cannot leave an empty initialized cache or late rows", async () => {
  setActivePinia(createPinia());const scope=effectScope();let complete,signal,calls=0;
  const list=scope.run(()=>useRecordList(key=>key,{getRequestRecordList:(_params,_parent,input)=>{++calls;signal=input;return new Promise(resolve=>{complete=resolve;});}}));
  const pending=list.loadFirst(DEFAULT_RECORD_FILTERS,"",2);scope.stop();assert.equal(signal.aborted,true);
  complete({items:[item("stale")],next_cursor:null,page:1,page_size:2,total:1,snapshot_at:1});await pending;
  assert.equal(list.store.initialized,false);assert.deepEqual(list.store.items,[]);assert.equal(list.loading.value,false);
  await list.loadFirst(DEFAULT_RECORD_FILTERS,"",2);assert.equal(calls,1);
});
