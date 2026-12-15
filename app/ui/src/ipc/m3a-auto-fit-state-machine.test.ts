import { describe, expect, it } from "vitest";

import { applyStep, consumerView, freshState } from "./m3a-auto-fit-consumer";
import { fixture } from "./m3a-auto-fit-mirror";
import { recordOf } from "./primitives";

// M3a 状态语义层（模拟，非真实运行时）：场景数据与 Rust 侧共读
// m3a-auto-fit-v1.json 的同一组 state_scenarios，逐步断言期望视图。
function assertExpect(view: Record<string, unknown>, step: unknown): void {
  const raw = recordOf(step, "step");
  if (raw.expect === undefined) {
    return;
  }
  const expected = recordOf(raw.expect, "step.expect");
  for (const [key, value] of Object.entries(expected)) {
    expect(view[key], key).toEqual(value);
  }
}

const AUDIT_COUNTERS = [
  "droppedOldSubPull",
  "droppedOldSubAutoFitPush",
  "droppedOldSubToastPush",
  "droppedStaleUndoResponse",
  "droppedStaleAutoFitPull",
  "droppedStaleAutoFitPush",
  "droppedStaleToastPull",
  "droppedDuplicateAutoFitPush",
  "droppedStaleToastPush",
  "droppedDuplicateToastPush",
  "droppedWrongSessionPush",
  "droppedTerminalResurrect",
  "droppedWhileUnavailable",
  "droppedStaleToastResponseSnapshot",
  "ignoredClicks",
  "ignoredStaleTimer",
  "closedStaleListeners",
  "preservedToastOnNullResponse",
] as const;

describe("M3a 消费端状态语义（模拟，非真实运行时）", () => {
  it("状态场景按夹具逐步一致", () => {
    for (const scenario of fixture.state_scenarios) {
      const state = freshState();
      for (const step of scenario.steps) {
        applyStep(state, step);
        assertExpect(consumerView(state), step);
      }
    }
  });

  it("每条审计计数至少被一个真实场景命中", () => {
    const totals = new Map<string, number>(AUDIT_COUNTERS.map((key) => [key, 0]));
    for (const scenario of fixture.state_scenarios) {
      const state = freshState();
      for (const step of scenario.steps) {
        applyStep(state, step);
      }
      for (const key of AUDIT_COUNTERS) {
        totals.set(key, (totals.get(key) ?? 0) + state[key]);
      }
    }
    for (const key of AUDIT_COUNTERS) {
      expect(totals.get(key) ?? 0, key).toBeGreaterThan(0);
    }
  });
});
