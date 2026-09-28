# Frontend console conventions

The frontend is the single-administrator Cyder management console. It exists
to help one operator inspect gateway health, request evidence, provider
runtime, User/Key governance, cost, FX, User wallet, and manager session state.
Pages should make those decisions quick to inspect and should keep the
existing light neutral visual system.

## Page and state ownership

Use the feature-first page layout under `front/src/pages/<page>/`:

- the routed page composes the workflow and connects services to components;
- page-private state, query synchronization, formatting, and async sequencing
  belong in page composables;
- page-private display types and emit contracts stay with the page;
- Pinia is reserved for state shared by more than one page;
- Manager requests use the domain service in `front/src/services/` and DTOs in
  that service or `front/src/services/types/`.

Shared components belong in `front/src/components/` only when they are used by
multiple pages or provide a generic control/layout contract. Shared UI
components receive data and events; they do not call Manager APIs. Reuse the
`front/src/components/ui` primitives before adding a local control. Use
`lucide-vue-next` for icon buttons and provide an accessible name.

## Layout and scrolling

The page height chain is viewport → layout → page → bounded content region.
`DefaultLayout` owns the primary page scroll. A long table owns its own
vertical and local horizontal scroll through the shared Table contract:

- toolbar and pagination remain outside the table scroll owner;
- the table header is sticky inside the same scrolling element as the body;
- header and first body columns keep the same geometry while the body scrolls;
- a border or card wrapper does not become a second scroll owner;
- short embedded tables use natural height, while long embedded tables are
  locally bounded;
- mobile cards stay readable and tables use local horizontal scrolling only
  where the columns require it.

Loading, error, and empty states replace the result region while retaining the
toolbar and filters. Do not hide the only recovery action inside a result
state. A dialog or drawer body uses the remaining height for scrolling; its
title and actions stay available.

## Dialogs, focus, and controls

Dialog and Drawer layers use the shared layer contract. A nested editor or
confirmation dialog is above its parent drawer, owns focus while open, and
closes with `Escape` one layer at a time. Closing a nested layer restores focus
to the control that opened it. Select, Popover, Dropdown, and Tooltip content
must remain above the layer that opened them and fit the current viewport.

Sensitive Manager actions keep the existing authentication boundary. A TOTP
field is a real six-digit numeric input with keyboard editing, paste,
autofill, disabled, and error states; the visual cells are presentation only.
Sensitive fields are cleared when their owning dialog unmounts. Do not add
TOTP requirements to ordinary API key create/update/delete operations unless
the Manager contract explicitly changes.

Use the shared Button, Input, Select, Checkbox, Dialog, Drawer, Popover,
Dropdown, Collapsible, Progress, Table, and Pagination primitives. Keep
semantic form, table, and content markup when it expresses business data;
shared primitives are not a reason to mechanically rewrite every `div`.

## Data, money, and status

Use explicit locale inputs for dates and numbers. Amounts transported as picos
or exact ratios remain strings at the API boundary and are formatted with
`BigInt` or the existing exact helpers. Do not parse financial picos through a
JavaScript `number`. Every monetary view names its role when more than one
value is present: original currency, frozen USD, and account debit are
separate views.

Display the reason for unavailable, partial, unsettled, expired, interrupted,
or failed data in operator language. A loading indicator is not a successful
empty state. A stale request response must not overwrite a newer selection;
page composables use request sequencing or cancellation for that boundary.
Date range controls use the shared IANA timezone and half-open natural-day
ranges. A trend and its detail view must retain the selected period when a
detail refresh completes.

## i18n and copy

English (`en`) is the source locale and Chinese (`zh`) is maintained beside it.
Every new runtime message is added to both
`front/src/i18n/locales/en/messages.json` and
`front/src/i18n/locales/zh/messages.json`, with matching message shape and
glossary terms. Use `vue-i18n` keys in templates and page logic. Preserve
identifiers, protocol names, and exact currency codes where they are operator
data; translate surrounding explanation and actions. Long labels and error
messages must wrap or scroll within their owning region without creating page
overflow.

## Required browser evidence

The canonical frontend suite is:

```text
rtk proxy node front/tests/browser/frontend-console-improvements-smoke.mjs
```

It runs the current built application through temporary local Manager fixtures
and system Chrome. The suite composes the following focused browser contracts
so each fixture remains independently useful:

- `table-scroll-contract-smoke.mjs`: seven main lists, embedded tables,
  Dashboard filters and rankings, API key debit/trend, Record overview/
  diagnostics/Payload/SSE, Rate Card list/edit, FX current/history/deep link/
  backfill, desktop/compact/mobile geometry, and English/Chinese Dashboard;
- `api-key-modal-layer-smoke.mjs`: nested API key Drawer/Dialog focus,
  Select/Popover layer ordering, Escape behavior, and desktop/mobile focus
  restoration;
- the existing `r9-7-security-smoke.mjs` remains a separate deployment security
  acceptance. It requires the generated R9.7 environment file and covers
  Manager login, TOTP reauthentication, sensitive action cleanup, artifact
  access, and mobile/desktop security boundaries; it is not silently folded
  into the local console suite.

The suite must use a built `front/dist`, must not use production credentials,
and must fail on browser errors, missing interaction results, page overflow,
misaligned sticky headers, or a fixture response that masks the expected API
contract. The static fixture is evidence for interaction and geometry; backend
amount, evidence, migration, and lifecycle claims require the real Rust tests
listed in `task/frontend-console-improvements.md`.

The fast non-browser checks remain:

```text
rtk npm --prefix front test
rtk npm --prefix front run i18n:check
rtk npm --prefix front run build
rtk npm --prefix front run security:check
```

When a page changes, update the owning Node test and the browser evidence
selector in the same change. Prefer a user action and an observable result;
checking a CSS class or source string alone is not browser evidence.
