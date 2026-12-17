import test from "node:test";
import assert from "node:assert/strict";
import { toolFailure } from "../dist/test-modules/tool-failure.js";
test("use the most specific failure evidence, never infer a retry from exit status", () => {
  for(const [key, kind] of Object.entries({
    "ENOSPC EIO":"capacity","ai.skill_cli_unavailable":"runtime","ModuleNotFoundError":"runtime",
    "permission denied":"scope","ai.rate_limited":"transport","ai.agent_operation_uncertain timeout":"uncertain",
    "failed while running test":"process","ai.model_no_vision":"invalid"
  })) assert.equal(toolFailure(key).kind,kind);
});
