/** Wait for the first eligible render; later verification or focus never refreshes data. */
export function createInitialRead(read: () => unknown, blocked: () => boolean) {
  let started = false;
  return () => {
    if (started || blocked()) return;
    started = true;
    return read();
  };
}
