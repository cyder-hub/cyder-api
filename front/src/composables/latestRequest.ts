/** Own one request generation, including transports that ignore cancellation. */
export function createLatestRequest() {
  let active: AbortController | null = null;
  let disposed = false;
  const cancel = () => { active?.abort(); active = null; };
  return {
    begin() {
      cancel();
      const controller = new AbortController();
      if (disposed) controller.abort();
      else active = controller;
      return { signal: controller.signal, current: () => !disposed && active === controller && !controller.signal.aborted };
    },
    cancel,
    dispose() { disposed = true; cancel(); },
  };
}
