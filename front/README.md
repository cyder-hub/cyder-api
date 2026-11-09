# Frontend development

The Vue console serves the unique admin, fixed managers and ordinary Users. Management operations follow the closed backend permission matrix. Every identity has the same current-User-only Home, Records, Statistics, Models, Keys, Sensitive content and Profile. Keep management authority and personal data ownership separate. See [identity and permissions](../docs/user-foundation.md).

## Stack and organization

Use Vue 3 Composition API, TypeScript, Vite, Pinia, Vue Router, Tailwind CSS 4, reka-ui, lucide-vue-next and vue-i18n.

Routed pages are composition roots for layout, component wiring, events and workflow composables. Page-private components, state and types stay together:

```text
front/src/pages/<page>/
  <PageName>Page.vue
  composables/use<Page><Workflow>.ts
  components/
  types.ts
```

Organize by business workflow. Avoid mechanical `state/query/viewModel/format` layers. Existing top-level routed files keep their actual route ownership; new page work uses the page directory. Pinia is for state shared across pages, not a second page-state layer.

Reuse `front/src/components/ui` before creating controls. Shared visual components belong in `components` only when reused or generic; they receive remote actions through props/events. Page-private controls live in their page. Request Patch, pricing and reasoning use their existing shared feature components.

Pure cross-page helpers belong in `front/src/utils`; page-private formatting stays with its workflow. Use explicit locale/timezone and shared money/date/number helpers. New API DTOs belong in the owning service or `services/types`, not global store types.

## Layout and interaction

Follow the [console conventions](../docs/frontend-console-conventions.md): minimal light black/white/gray, shared ConsoleShell, high useful density and mobile-first behavior. Admin and personal shells share layout rules; login and standalone settings have their independent shells.

Use one clear scroll owner per long view. Keep titles, filters and required context visible; tables scroll in their content region, retain horizontal overflow for real columns, and use existing mobile card/list projections. Avoid nested body/table vertical scrollbars. Long dialogs have bounded content and stable actions; preserve focus, keyboard and dismissal behavior.

Use `cn` and Tailwind utilities. Introduce `class-variance-authority` variants only for a reused variant contract. Do not add decorative dashboard elements or expose implementation details in user flows. Troubleshooting should show actual state, scope and safe failure context near the affected block.

Translations use existing namespaces and dynamic-key registration. Add both languages and check dynamic selector/error/status paths. Visible copy describes current behavior, without internal schema numbers or implementation stages.

## HTTP, authentication and state

All API clients use `front/src/services/http.ts`. Keep `/api/me/*` methods in self services and `/api/admin/*` methods in management services. Do not grow a generic global API object or add ad hoc fetch wrappers.

Backend permissions authorize real operations. UI visibility is a matching affordance, not authorization. Manager must not load admin-only User details, Key options or financial/account governance. Group membership uses its safe selector; diagnostics read the admin-selected consumer identity without offering a manager replacement selector.

Account switch/logout cancels pending requests, invalidates generations, clears personal/shared session snapshots and closes one-time Secret displays. Plaintext Keys, credentials, passwords and TOTP material never enter browser persistence. Preserve real User/Key IDs, credential generations, CAS revisions and short-lived proof purposes; do not infer identity from a username or cached role alone.

Each workflow owns loading, partial failure, stale response suppression, cancellation and retry. A response for an older identity, input serial or configuration generation cannot overwrite current state. Provider allowance is manual, session-only and separately scoped from generation. Unknown/failed/not-subscribed/unlimited states do not become zero.

Business reads happen on entry, changed filters/page, successful save or an explicit supported refresh/retry. Do not add polling on idle, focus or visibility. Personal blocks recover interrupted work under the current identity, preserving completed blocks and their explicit independent snapshots. Diagnostic queue/results stay in memory and use the existing cancellation confirmation; a missing receipt does not prove no charge.

## Data contracts

Money and large counts use exact decimal strings. Picos are `10^-12`; display rounding is separate from arithmetic. Do not parse financial values through JavaScript Number, recompute saved FX/prices or infer unknown money from zero. Price adjustment input uses exact `factor_permille` semantics, 1000=one, with at most three multiplier decimals.

Management statistics keep Request/Component views, separate original currencies and saved USD, and independent time/block results. Personal statistics expose only the current User's whole-request wallet participation and safe explanations. Query completeness, usage/pricing/settlement knowledge and posted zero are separate facts. Current model labels do not replace saved immutable identities.

Request Patch uses ordinary create/update/reenable/delete, current inheritance, Explain and Registry. Submit current valid state with its real revision; do not add mutation-preview tickets, fingerprints or impact-confirmation flows. Sensitive preview and diagnostic preview remain their separate current features.

Record detail reads saved primary/tool/Artifact/transform facts. The browser Artifact analysis worker has its own bounded CPU/memory/time and safe copy/export rules; normal raw download remains a distinct flow. An absent sensitive summary is not proof that protection ran. See [Artifacts](../docs/request-payload-artifacts.md) and [sensitive content](../docs/sensitive-content.md).

## Verification

```bash
npm --prefix front ci
npm --prefix front run i18n:check
npm --prefix front test
npm --prefix front run build
npm --prefix front run security:check
node front/tests/browser/console.mjs
```

Build includes TypeScript validation. Run security checks after build because they inspect `dist/index.html`. Pure state/route/view-model tests use the current `front/tests/*.test.mjs` Node style. UI interaction changes use the native browser driver and real current-base fixture; do not introduce another test framework or resurrect historical fixtures.

The browser suite owns Chrome, bounded fixture subprocesses and cleanup. Each global YAML configuration runs in an independent process. Keep production assets fixed while a browser run is active. External resources must be dedicated and actually available; a skipped/zero-selected case does not establish coverage.

The [benchmark contract](../scripts/benchmark/contract.md) defines 28 frontend scenarios across two viewports and four pages. The unified runner builds production assets and measures actual navigation/actions through required reads and stable DOM, with preparation/login separate. DOM completion is not screen paint; cross-document processing counter deltas remain unavailable. Check runs are separate from formal samples, with no historical comparison or performance threshold.

See [backend architecture](../docs/backend-architecture.md), [OpenAPI](../docs/openapi/), [statistics](../docs/home-usage-accounting.md), [performance observations](../docs/performance-logs.md) and [connection examples](../docs/connection-examples.md).
