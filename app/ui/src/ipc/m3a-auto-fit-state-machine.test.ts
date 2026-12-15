import { describe, expect, it } from "vitest";

import {
  fixture,
  parseAutoFitSnapshot,
  parseAutoFitToastSnapshot,
  parseUndoAutoFitToastResponse,
  type AutoFitSnapshot,
  type AutoFitToastSnapshot,
} from "./m3a-auto-fit-mirror";
import { fail, recordOf, stringOf, uIntOf } from "./primitives";
import type { UndoState } from "./types";

// M3a 状态语义层（模拟，非真实运行时）：本地订阅代次、本地时钟、待发撤销意图、
// 高水位与丢弃计数只存在于本测试的参考状态机，不上线缆。场景数据与 Rust 侧
// 共读 m3a-auto-fit-v1.json 的同一组 state_scenarios。
interface ToastHighWater {
  sessionId: string;
  toastId: string;
  revision: number;
  issuedAtMs: number;
  terminal: boolean;
}

interface ConsumerState {
  generation: number;
  available: boolean;
  nowMs: number;
  autoFit: AutoFitSnapshot | null;
  autoFitHighWater: { sessionId: string; stateVersion: number } | null;
  toast: AutoFitToastSnapshot | null;
  toastHighWater: ToastHighWater | null;
  pendingUndoToastId: string | null;
  lastUndoResult: string | null;
  lastUndoState: UndoState | null;
  ignoredClicks: number;
  droppedOldSubAutoFitPush: number;
  droppedOldSubToastPush: number;
  droppedOldSubPull: number;
  droppedDuplicateAutoFitPush: number;
  droppedStaleAutoFitPush: number;
  droppedStaleAutoFitPull: number;
  droppedDuplicateToastPush: number;
  droppedStaleToastPush: number;
  droppedStaleToastPull: number;
  droppedWrongSessionPush: number;
  droppedTerminalResurrect: number;
  droppedWhileUnavailable: number;
  droppedStaleUndoResponse: number;
  droppedStaleToastResponseSnapshot: number;
}

function freshState(): ConsumerState {
  return {
    generation: 0,
    available: true,
    nowMs: 0,
    autoFit: null,
    autoFitHighWater: null,
    toast: null,
    toastHighWater: null,
    pendingUndoToastId: null,
    lastUndoResult: null,
    lastUndoState: null,
    ignoredClicks: 0,
    droppedOldSubAutoFitPush: 0,
    droppedOldSubToastPush: 0,
    droppedOldSubPull: 0,
    droppedDuplicateAutoFitPush: 0,
    droppedStaleAutoFitPush: 0,
    droppedStaleAutoFitPull: 0,
    droppedDuplicateToastPush: 0,
    droppedStaleToastPush: 0,
    droppedStaleToastPull: 0,
    droppedWrongSessionPush: 0,
    droppedTerminalResurrect: 0,
    droppedWhileUnavailable: 0,
    droppedStaleUndoResponse: 0,
    droppedStaleToastResponseSnapshot: 0,
  };
}

function autoFitDisplay(state: ConsumerState): string {
  if (!state.available) {
    return "unavailable";
  }
  const snapshot = state.autoFit;
  if (snapshot === null) {
    return "unknown";
  }
  if (!snapshot.switchEnabled) {
    return "off";
  }
  return snapshot.paused ? "paused" : "on";
}

function consumerView(state: ConsumerState): Record<string, unknown> {
  const toast = state.toast;
  const snapshot = state.autoFit;
  return {
    generation: state.generation,
    autoFitAvailable: state.available,
    autoFitDisplay: autoFitDisplay(state),
    sessionId: toast?.sessionId ?? snapshot?.sessionId ?? null,
    switchEnabled: snapshot?.switchEnabled ?? null,
    paused: snapshot?.paused ?? null,
    effectiveEnabled: snapshot?.effectiveEnabled ?? null,
    autoFitStateVersion: snapshot?.stateVersion ?? null,
    toastId: toast?.toastId ?? null,
    toastPhase: toast?.phase ?? null,
    toastRevision: toast?.revision ?? null,
    affectedCount: toast?.affectedCount ?? null,
    promptVisible:
      state.available && toast !== null && toast.phase === "shown" && state.nowMs < toast.expiresAtMs,
    pendingUndoToastId: state.pendingUndoToastId,
    lastUndoResult: state.lastUndoResult,
    undoPhase: state.lastUndoState?.phase ?? null,
    canUndo: state.lastUndoState?.canUndo ?? null,
    undoHistoryDepth: state.lastUndoState?.historyDepth ?? null,
    undoFailedCount: state.lastUndoState?.failedCount ?? null,
    ignoredClicks: state.ignoredClicks,
    droppedOldSubAutoFitPush: state.droppedOldSubAutoFitPush,
    droppedOldSubToastPush: state.droppedOldSubToastPush,
    droppedOldSubPull: state.droppedOldSubPull,
    droppedDuplicateAutoFitPush: state.droppedDuplicateAutoFitPush,
    droppedStaleAutoFitPush: state.droppedStaleAutoFitPush,
    droppedStaleAutoFitPull: state.droppedStaleAutoFitPull,
    droppedDuplicateToastPush: state.droppedDuplicateToastPush,
    droppedStaleToastPush: state.droppedStaleToastPush,
    droppedStaleToastPull: state.droppedStaleToastPull,
    droppedWrongSessionPush: state.droppedWrongSessionPush,
    droppedTerminalResurrect: state.droppedTerminalResurrect,
    droppedWhileUnavailable: state.droppedWhileUnavailable,
    droppedStaleUndoResponse: state.droppedStaleUndoResponse,
    droppedStaleToastResponseSnapshot: state.droppedStaleToastResponseSnapshot,
  };
}

type Decision = "accept" | "duplicate" | "stale" | "wrong-session" | "resurrect";

function updateToastHighWater(state: ConsumerState, incoming: AutoFitToastSnapshot): void {
  state.toastHighWater = {
    sessionId: incoming.sessionId,
    toastId: incoming.toastId,
    revision: incoming.revision,
    issuedAtMs: incoming.issuedAtMs,
    terminal: incoming.phase !== "shown",
  };
  state.toast = incoming;
}

function considerToast(
  state: ConsumerState,
  incoming: AutoFitToastSnapshot,
  allowSessionReset: boolean,
): Decision {
  const high = state.toastHighWater;
  if (high === null) {
    return "accept";
  }
  if (incoming.sessionId !== high.sessionId) {
    return allowSessionReset ? "accept" : "wrong-session";
  }
  if (incoming.toastId === high.toastId) {
    if (high.terminal && incoming.phase === "shown") {
      return "resurrect";
    }
    if (incoming.revision < high.revision) {
      return "stale";
    }
    return incoming.revision === high.revision ? "duplicate" : "accept";
  }
  return incoming.issuedAtMs < high.issuedAtMs ? "stale" : "accept";
}

function applyToastPush(state: ConsumerState, incoming: AutoFitToastSnapshot): void {
  const decision = considerToast(state, incoming, false);
  if (decision === "accept") {
    updateToastHighWater(state, incoming);
  } else if (decision === "duplicate") {
    state.droppedDuplicateToastPush += 1;
  } else if (decision === "stale") {
    state.droppedStaleToastPush += 1;
  } else if (decision === "wrong-session") {
    state.droppedWrongSessionPush += 1;
  } else {
    state.droppedTerminalResurrect += 1;
  }
}

function applyToastPull(state: ConsumerState, incoming: AutoFitToastSnapshot | null): void {
  if (incoming === null) {
    state.toast = null;
    return;
  }
  const decision = considerToast(state, incoming, true);
  if (decision === "accept" || decision === "duplicate") {
    updateToastHighWater(state, incoming);
  } else {
    state.droppedStaleToastPull += 1;
  }
}

function applyAutoFitPush(state: ConsumerState, incoming: AutoFitSnapshot): void {
  const high = state.autoFitHighWater;
  if (high === null) {
    state.autoFit = incoming;
    state.autoFitHighWater = { sessionId: incoming.sessionId, stateVersion: incoming.stateVersion };
  } else if (incoming.sessionId !== high.sessionId) {
    state.droppedWrongSessionPush += 1;
  } else if (incoming.stateVersion < high.stateVersion) {
    state.droppedStaleAutoFitPush += 1;
  } else if (incoming.stateVersion === high.stateVersion) {
    state.droppedDuplicateAutoFitPush += 1;
  } else {
    state.autoFit = incoming;
    state.autoFitHighWater = { sessionId: incoming.sessionId, stateVersion: incoming.stateVersion };
  }
}

function applyAutoFitPull(state: ConsumerState, incoming: AutoFitSnapshot): void {
  const high = state.autoFitHighWater;
  const stale =
    high !== null && incoming.sessionId === high.sessionId && incoming.stateVersion < high.stateVersion;
  if (stale) {
    state.droppedStaleAutoFitPull += 1;
    return;
  }
  state.autoFit = incoming;
  state.autoFitHighWater = { sessionId: incoming.sessionId, stateVersion: incoming.stateVersion };
}

function sourceGeneration(step: Record<string, unknown>): number {
  return uIntOf(step.sourceGeneration, "step.sourceGeneration");
}

function gateStep(state: ConsumerState, step: Record<string, unknown>, kind: string): boolean {
  if (!state.available) {
    state.droppedWhileUnavailable += 1;
    return false;
  }
  if (sourceGeneration(step) !== state.generation) {
    if (kind === "pushAutoFit") {
      state.droppedOldSubAutoFitPush += 1;
    } else if (kind === "pushToast") {
      state.droppedOldSubToastPush += 1;
    } else if (kind === "undoResponse") {
      state.droppedStaleUndoResponse += 1;
    } else {
      state.droppedOldSubPull += 1;
    }
    return false;
  }
  return true;
}

function handleUndoResponse(state: ConsumerState, step: Record<string, unknown>): void {
  if (!gateStep(state, step, "undoResponse")) {
    return;
  }
  const response = parseUndoAutoFitToastResponse(step.response);
  state.pendingUndoToastId = null;
  state.lastUndoResult = response.result;
  state.lastUndoState = response.undoState;
  if (response.toast === null) {
    state.toast = null;
    return;
  }
  const decision = considerToast(state, response.toast, false);
  if (decision === "accept") {
    updateToastHighWater(state, response.toast);
  } else {
    state.droppedStaleToastResponseSnapshot += 1;
  }
}

function handleClickUndo(state: ConsumerState, step: Record<string, unknown>): void {
  state.nowMs = uIntOf(step.nowMs, "step.nowMs");
  const toast = state.toast;
  if (
    state.available &&
    toast !== null &&
    toast.phase === "shown" &&
    state.nowMs < toast.expiresAtMs &&
    state.pendingUndoToastId === null
  ) {
    state.pendingUndoToastId = toast.toastId;
  } else {
    state.ignoredClicks += 1;
  }
}

function applyStep(state: ConsumerState, value: unknown): void {
  const step = recordOf(value, "step");
  const kind = stringOf(step.kind, "step.kind");
  if (kind === "subscribeFresh") {
    state.generation += 1;
    state.available = true;
    state.autoFit = null;
    state.toast = null;
    state.pendingUndoToastId = null;
  } else if (kind === "markUnavailable") {
    state.available = false;
    state.autoFit = null;
    state.toast = null;
    state.pendingUndoToastId = null;
  } else if (kind === "tick") {
    state.nowMs = uIntOf(step.nowMs, "step.nowMs");
  } else if (kind === "clickUndo") {
    handleClickUndo(state, step);
  } else if (kind === "pushAutoFit") {
    if (gateStep(state, step, kind)) {
      applyAutoFitPush(state, parseAutoFitSnapshot(step.snapshot));
    }
  } else if (kind === "pullAutoFit") {
    if (gateStep(state, step, kind)) {
      applyAutoFitPull(state, parseAutoFitSnapshot(step.snapshot));
    }
  } else if (kind === "pushToast") {
    if (gateStep(state, step, kind)) {
      applyToastPush(state, parseAutoFitToastSnapshot(step.snapshot));
    }
  } else if (kind === "pullToast") {
    if (gateStep(state, step, kind)) {
      applyToastPull(state, step.snapshot === null ? null : parseAutoFitToastSnapshot(step.snapshot));
    }
  } else if (kind === "undoResponse") {
    handleUndoResponse(state, step);
  } else {
    fail(`step.kind:${kind}`);
  }
}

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
});
