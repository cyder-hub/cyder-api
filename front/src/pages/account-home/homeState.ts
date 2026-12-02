import { createPersonalReadBlock, createPersonalReadQueue, readTerminal } from "../personalRead.ts";
import type { PersonalPageMeasurement, PersonalReadScope } from "../personalRead.ts";
import type { SelfOverview } from "../../services/types/self.ts";
import type { SelfStatisticsLifetime, SelfStatisticsToday } from "../../services/types/selfStatistics.ts";

interface Dependencies extends PersonalReadScope {
  overview(signal: AbortSignal, parent?: string): Promise<SelfOverview>;
  today(signal: AbortSignal, parent?: string): Promise<SelfStatisticsToday>;
  lifetime(signal: AbortSignal, parent?: string): Promise<SelfStatisticsLifetime>;
  beginMeasurement?(): PersonalPageMeasurement | null;
}

export function createSelfHomeState(deps: Dependencies, notify: () => void = () => {}) {
  const queue = createPersonalReadQueue();
  let started = false, parent: string | undefined;
  let measurement: PersonalPageMeasurement | null = null;
  function changed() {
    notify();
    if (measurement && blocks.every(block => readTerminal(block.state.status))) {
      const current = measurement; measurement = null;
      current.ready();
      current.finish(blocks.some(block => block.state.status === "failure") ? "FAILURE" : "SUCCESS");
    }
  }
  const overview = createPersonalReadBlock<SelfOverview>(deps, changed, queue);
  const today = createPersonalReadBlock<SelfStatisticsToday>(deps, changed, queue);
  const lifetime = createPersonalReadBlock<SelfStatisticsLifetime>(deps, changed, queue);
  const blocks = [overview, today, lifetime];
  function resume() {
    if (deps.blocked()) return;
    queue.resume();
    if (!started) { started = true; measurement = deps.beginMeasurement?.() ?? null; parent = measurement?.parent_id; }
    // Queue order starts account + today, then lifetime as soon as either settles.
    void overview.read(signal => deps.overview(signal, parent));
    void today.read(signal => deps.today(signal, parent));
    void lifetime.read(signal => deps.lifetime(signal, parent));
  }
  function pause() {
    measurement?.finish("CANCELLED"); measurement = null;
    blocks.forEach(block => block.interrupt()); queue.pause();
  }
  function clear() {
    pause(); started = false; parent = undefined;
    blocks.forEach(block => block.reset());
  }
  function retry(name: "overview" | "today" | "lifetime") {
    const index = ["overview", "today", "lifetime"].indexOf(name);
    const block = blocks[index]!;
    if (deps.blocked() || block.state.status !== "failure") return;
    block.reset();
    // Explicit branches keep each reader paired with its own result type.
    if (index === 0) void overview.read(signal => deps.overview(signal, parent));
    else if (index === 1) void today.read(signal => deps.today(signal, parent));
    else void lifetime.read(signal => deps.lifetime(signal, parent));
  }
  return { state: { overview: overview.state, today: today.state, lifetime: lifetime.state }, queue,
    parent: () => parent, resume, pause, clear, retry };
}
