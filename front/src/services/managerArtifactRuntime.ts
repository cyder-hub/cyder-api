import {
  gateProtectedManagerRequest,
  recoverProtectedManagerRequest,
} from "./http.ts";
import { createManagerArtifactTransport } from "./managerArtifactTransport.ts";

const managerArtifactTransport = createManagerArtifactTransport({
  fetch: (...args) => globalThis.fetch(...args),
  gateProtectedRequest: gateProtectedManagerRequest,
  recoverProtectedRequest: recoverProtectedManagerRequest,
});

export const readManagerArtifact = managerArtifactTransport.readArtifact;
export const downloadManagerArtifact = managerArtifactTransport.downloadArtifact;
