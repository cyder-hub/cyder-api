import test from "node:test";
import assert from "node:assert/strict";

import { normalizeMutationError } from "../src/composables/mutationErrors.ts";
test("native committed publication failures retain receipts without preview conflict state", () => {
  const committed = normalizeMutationError({
    response: {
      status: 503,
      data: {
        code: 1202,
        committed: true,
        resource: {
          type: "REQUEST_PATCH",
          receipt: {
            resource_kind: "REQUEST_PATCH",
            resource_id: 19,
            revision: 4,
          },
        },
      },
    },
  });
  assert.equal(committed.committedRuntimeFailure?.type, "REQUEST_PATCH");
  assert.deepEqual(committed.committedRuntimeFailure.receipt, {resource_kind:"REQUEST_PATCH",resource_id:19,revision:4});
  assert.equal("stateConflict" in committed, false);
});

test("derived-name conflicts retain every server-reported base owner", () => {
  const normalized = normalizeMutationError({
    response: {
      status: 409,
      data: {
        code: 1210,
        symbol: "LOGICAL_PUBLIC_NAME_CONFLICT",
        public_name: "stable-chat-fast",
        owners: [
          { logical_model_id: 41, base_name: "stable-chat" },
          { logical_model_id: 42, base_name: "other-chat" },
        ],
      },
    },
  });
  assert.deepEqual(normalized.publicNameConflict, {
    publicName: "stable-chat-fast",
    owners: [
      { logical_model_id: 41, base_name: "stable-chat" },
      { logical_model_id: 42, base_name: "other-chat" },
    ],
  });
});
