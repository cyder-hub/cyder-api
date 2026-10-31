import { createPersonalReadQueue, readTerminal } from "../pages/personalRead.ts";
import type { PersonalPageMeasurement, PersonalReadScope } from "../pages/personalRead.ts";
import { createAdminReadBlock, assertAdminDefinition } from "./adminStatisticsRead.ts";
import { ADMIN_STATISTICS_DEFINITION } from "../services/types/adminStatistics.ts";
import type { AdminContext, AdminHome, AdminHomeInput, AdminOverview } from "../services/types/adminStatistics.ts";

interface Dependencies<Fx> extends PersonalReadScope {
  context(signal: AbortSignal, parent?: string): Promise<AdminContext>;
  overview(signal: AbortSignal, parent?: string): Promise<AdminOverview>;
  fx(signal: AbortSignal, parent?: string): Promise<Fx>;
  today(input: AdminHomeInput, signal: AbortSignal, parent?: string): Promise<AdminHome>;
  lifetime(input: AdminHomeInput, signal: AbortSignal, parent?: string): Promise<AdminHome>;
  beginMeasurement?(): PersonalPageMeasurement | null;
}
export function createAdminHomeState<Fx>(deps: Dependencies<Fx>, notify: () => void = () => {}) {
  const queue = createPersonalReadQueue();
  let round = 0, started = false, parent: string | undefined;
  let measurement: PersonalPageMeasurement | null = null;
  function changed() {
    notify();
    if (measurement && blocks.every(block => readTerminal(block.state.status))) {
      const owned = measurement; measurement = null; owned.ready();
      owned.finish(blocks.some(block => block.state.status === "failure" || block.state.status === "dependency") ? "FAILURE" : "SUCCESS");
    }
  }
  const context = createAdminReadBlock<AdminContext>(deps, changed, queue);
  const overview = createAdminReadBlock<AdminOverview>(deps, changed, queue);
  const fx = createAdminReadBlock<Fx>(deps, changed, queue);
  const today = createAdminReadBlock<AdminHome>(deps, changed, queue);
  const lifetime = createAdminReadBlock<AdminHome>(deps, changed, queue);
  const blocks = [context, overview, fx, today, lifetime];
  function input(): AdminHomeInput { return { as_of_ms: context.state.data!.server_time_ms, expected_definition: ADMIN_STATISTICS_DEFINITION }; }
  function readToday() { const request = input(); void today.read(signal => deps.today(request, signal, parent)); }
  function readLifetime() { const request = input(); void lifetime.read(signal => deps.lifetime(request, signal, parent)); }
  async function readContext() {
    const version = round;
    await context.read(async signal => { const value = await deps.context(signal, parent); assertAdminDefinition(value.definition); return value; });
    if (version !== round || deps.blocked()) return;
    if (context.state.status === "success") { readToday(); readLifetime(); }
    else if (context.state.status === "failure") {
      for (const block of [today, lifetime]) if (block.state.status === "idle") block.reset("dependency");
    }
  }
  function readOverview() { void overview.read(async signal => { const value = await deps.overview(signal, parent); assertAdminDefinition(value.definition); return value; }); }
  function readFx() { void fx.read(signal => deps.fx(signal, parent)); }
  function resume() {
    if (deps.blocked()) return;
    queue.resume();
    if (!started) { started = true; measurement = deps.beginMeasurement?.() ?? null; parent = measurement?.parent_id; }
    readOverview(); readFx();
    if (context.state.status === "success") { readToday(); readLifetime(); } else void readContext();
  }
  function pause() { measurement?.finish("CANCELLED"); measurement = null; blocks.forEach(block => block.interrupt()); queue.pause(); }
  function retry(name: "context" | "overview" | "fx" | "today" | "lifetime") {
    if (deps.blocked()) return;
    const block = { context, overview, fx, today, lifetime }[name];
    if (block.state.status !== "failure" || block.state.issue?.reason === "DEFINITION_CONFLICT") return;
    block.reset();
    if (name === "context") { for (const value of [today, lifetime]) if (value.state.status === "dependency") value.reset(); void readContext(); }
    else if (name === "overview") readOverview(); else if (name === "fx") readFx();
    else if (name === "today") readToday(); else readLifetime();
  }
  function clear() { round++; pause(); started = false; parent = undefined; blocks.forEach(block => block.reset()); }
  return { state: { context: context.state, overview: overview.state, fx: fx.state, today: today.state, lifetime: lifetime.state }, queue, resume, pause, clear, retry };
}
