export const createRecordDrawerCloseGate = (close: () => void) => {
  let closeRequested = false;

  return {
    requestClose: () => {
      if (closeRequested) return false;
      closeRequested = true;
      close();
      return true;
    },
    reset: () => {
      closeRequested = false;
    },
  };
};
