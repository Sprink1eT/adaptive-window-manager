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

// M3a 状态语义层（模拟，非真实运行时）：本地订阅代次、拉取同步令牌、本地时钟、
// 待发撤销意图、高水位与丢弃计数只存在于本测试的参考状态机，不上线缆。
// 判序一律用 (sessionId, toastSeq, revision) 字典序，issuedAtMs 不参与跨提示判序。
// 场景数据与 Rust 侧共读 m3a-auto-fit-v1.json 的同一组 state_scenarios。
interface ToastHighWater {
  sessionId: string;
  toastId: string;
  toastSeq: number;
  revision: number;
  terminal: boolean;
}

interface PendingUndo {
  toastId: string;
  toastSeq: number;
}

interface ConsumerState {
  generation: number;
  begunGeneration: number;
  liveListenerGenerations: number[];
  closedStaleListeners: number;
  available: boolean;
  nowMs: number;
  autoFit: AutoFitSnapshot | null;
  autoFitHighWater: { sessionId: string; stateVersion: number } | null;
  toast: AutoFitToastSnapshot | null;
  toastHighWater: ToastHighWater | null;
  pendingUndo: PendingUndo | null;
  pendingToastPullToken: number | null;
  toastPullTokenCounter: number;
  toastPullCaptures: Map<string, { generation: number; token: number }>;
  pushAdvancedDuringSync: boolean;
  lastUndoResult: string | null;
  lastUndoState: UndoState | null;
  ignoredClicks: number;
  preservedToastOnNullResponse: number;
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
    begunGeneration: 0,
    liveListenerGenerations: [],
    closedStaleListeners: 0,
    available: true,
    nowMs: 0,
    autoFit: null,
    autoFitHighWater: null,
    toast: null,
    toastHighWater: null,
    pendingUndo: null,
    pendingToastPullToken: null,
    toastPullTokenCounter: 0,
    toastPullCaptures: new Map(),
    pushAdvancedDuringSync: false,
    lastUndoResult: null,
    lastUndoState: null,
    ignoredClicks: 0,
    preservedToastOnNullResponse: 0,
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

function resetSubscription(state: ConsumerState, generation: number): void {
  state.generation = generation;
  state.begunGeneration = generation;
  state.available = true;
  state.autoFit = null;
  state.toast = null;
  state.pendingUndo = null;
  state.pendingToastPullToken = null;
  state.pushAdvancedDuringSync = false;
  state.toastPullCaptures.clear();
  state.liveListenerGenerations = [generation];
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
    begunGeneration: state.begunGeneration,
    liveListenerGenerations: state.liveListenerGenerations,
    closedStaleListeners: state.closedStaleListeners,
    autoFitAvailable: state.available,
    autoFitDisplay: autoFitDisplay(state),
    sessionId: toast?.sessionId ?? snapshot?.sessionId ?? null,
    switchEnabled: snapshot?.switchEnabled ?? null,
    paused: snapshot?.paused ?? null,
    effectiveEnabled: snapshot?.effectiveEnabled ?? null,
    autoFitStateVersion: snapshot?.stateVersion ?? null,
    toastId: toast?.toastId ?? null,
    toastSeq: toast?.toastSeq ?? null,
    toastPhase: toast?.phase ?? null,
    toastRevision: toast?.revision ?? null,
    affectedCount: toast?.affectedCount ?? null,
    promptVisible:
      state.available && toast !== null && toast.phase === "shown" && state.nowMs < toast.expiresAtMs,
    pendingUndoToastId: state.pendingUndo?.toastId ?? null,
    pushAdvancedDuringSync: state.pushAdvancedDuringSync,
    lastUndoResult: state.lastUndoResult,
    undoPhase: state.lastUndoState?.phase ?? null,
    canUndo: state.lastUndoState?.canUndo ?? null,
    undoHistoryDepth: state.lastUndoState?.historyDepth ?? null,
    undoFailedCount: state.lastUndoState?.failedCount ?? null,
    ignoredClicks: state.ignoredClicks,
    preservedToastOnNullResponse: state.preservedToastOnNullResponse,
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

function knownSessionId(state: ConsumerState): string | null {
  return state.toastHighWater?.sessionId ?? state.autoFitHighWater?.sessionId ?? null;
}

function considerToast(
  state: ConsumerState,
  incoming: AutoFitToastSnapshot,
  allowSessionReset: boolean,
): Decision {
  const high = state.toastHighWater;
  if (high === null) {
    const known = knownSessionId(state);
    return known !== null && incoming.sessionId !== known ? "wrong-session" : "accept";
  }
  if (incoming.sessionId !== high.sessionId) {
    return allowSessionReset ? "accept" : "wrong-session";
  }
  if (incoming.toastId === high.toastId && incoming.toastSeq === high.toastSeq) {
    if (high.terminal && incoming.phase === "shown") {
      return "resurrect";
    }
    if (incoming.revision < high.revision) {
      return "stale";
    }
    return incoming.revision === high.revision ? "duplicate" : "accept";
  }
  return incoming.toastSeq <= high.toastSeq ? "stale" : "accept";
}

function updateToastHighWater(state: ConsumerState, incoming: AutoFitToastSnapshot): void {
  state.toastHighWater = {
    sessionId: incoming.sessionId,
    toastId: incoming.toastId,
    toastSeq: incoming.toastSeq,
    revision: incoming.revision,
    terminal: incoming.phase !== "shown",
  };
  state.toast = incoming;
}

function applyToastPush(state: ConsumerState, incoming: AutoFitToastSnapshot): void {
  const decision = considerToast(state, incoming, false);
  if (decision === "accept") {
    updateToastHighWater(state, incoming);
    if (state.pendingToastPullToken !== null) {
      state.pushAdvancedDuringSync = true;
    }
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
    if (state.pendingToastPullToken !== null && state.pushAdvancedDuringSync) {
      state.droppedStaleToastPull += 1;
    } else {
      state.toast = null;
    }
    state.pendingToastPullToken = null;
    state.pushAdvancedDuringSync = false;
    return;
  }
  const decision = considerToast(state, incoming, true);
  if (decision === "accept" || decision === "duplicate") {
    updateToastHighWater(state, incoming);
    if (
      state.autoFitHighWater !== null &&
      state.autoFitHighWater.sessionId !== incoming.sessionId
    ) {
      state.autoFit = null;
      state.autoFitHighWater = null;
    }
  } else {
    state.droppedStaleToastPull += 1;
  }
  state.pendingToastPullToken = null;
  state.pushAdvancedDuringSync = false;
}

function clearOldSessionToast(state: ConsumerState, newSessionId: string): void {
  if (state.toastHighWater !== null && state.toastHighWater.sessionId !== newSessionId) {
    state.toast = null;
    state.toastHighWater = null;
    state.pendingUndo = null;
    state.pendingToastPullToken = null;
    state.pushAdvancedDuringSync = false;
  }
}

function acceptAutoFit(state: ConsumerState, incoming: AutoFitSnapshot): void {
  const previousSession = state.autoFitHighWater?.sessionId ?? null;
  state.autoFit = incoming;
  state.autoFitHighWater = { sessionId: incoming.sessionId, stateVersion: incoming.stateVersion };
  if (previousSession !== null && previousSession !== incoming.sessionId) {
    clearOldSessionToast(state, incoming.sessionId);
  }
}

function applyAutoFitPush(state: ConsumerState, incoming: AutoFitSnapshot): void {
  const high = state.autoFitHighWater;
  if (high === null) {
    const known = knownSessionId(state);
    if (known !== null && incoming.sessionId !== known) {
      state.droppedWrongSessionPush += 1;
    } else {
      acceptAutoFit(state, incoming);
    }
  } else if (incoming.sessionId !== high.sessionId) {
    state.droppedWrongSessionPush += 1;
  } else if (incoming.stateVersion < high.stateVersion) {
    state.droppedStaleAutoFitPush += 1;
  } else if (incoming.stateVersion === high.stateVersion) {
    state.droppedDuplicateAutoFitPush += 1;
  } else {
    acceptAutoFit(state, incoming);
  }
}

function applyAutoFitPull(state: ConsumerState, incoming: AutoFitSnapshot): void {
  const high = state.autoFitHighWater;
  const stale =
    high !== null && incoming.sessionId === high.sessionId && incoming.stateVersion < high.stateVersion;
  if (stale) {
    state.droppedStaleAutoFitPull += 1;
  } else {
    acceptAutoFit(state, incoming);
  }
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
  const target = state.pendingUndo;
  const response = parseUndoAutoFitToastResponse(step.response);
  state.pendingUndo = null;
  state.lastUndoResult = response.result;
  state.lastUndoState = response.undoState;
  if (response.toast === null) {
    const current = state.toast;
    if (
      current !== null &&
      target !== null &&
      current.toastId === target.toastId &&
      current.toastSeq === target.toastSeq
    ) {
      state.toast = null;
    } else if (current !== null) {
      state.preservedToastOnNullResponse += 1;
    }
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
    state.pendingUndo === null
  ) {
    state.pendingUndo = { toastId: toast.toastId, toastSeq: toast.toastSeq };
  } else {
    state.ignoredClicks += 1;
  }
}

function applySubscribeStep(state: ConsumerState, step: Record<string, unknown>, kind: string): boolean {
  if (kind === "subscribeFresh") {
    resetSubscription(state, Math.max(state.generation, state.begunGeneration) + 1);
  } else if (kind === "beginSubscribe") {
    state.begunGeneration = Math.max(state.begunGeneration, state.generation) + 1;
  } else if (kind === "completeSubscribe") {
    const generation = uIntOf(step.subscribeGeneration, "step.subscribeGeneration");
    if (generation === state.begunGeneration) {
      resetSubscription(state, generation);
    } else {
      state.closedStaleListeners += 1;
    }
  } else if (kind === "resolveStaleListen") {
    const generation = uIntOf(step.subscribeGeneration, "step.subscribeGeneration");
    if (generation !== state.generation) {
      state.closedStaleListeners += 1;
    }
  } else if (kind === "startToastPull") {
    const pullId = stringOf(step.pullId, "step.pullId");
    state.toastPullTokenCounter += 1;
    state.pendingToastPullToken = state.toastPullTokenCounter;
    state.toastPullCaptures.set(pullId, {
      generation: state.generation,
      token: state.pendingToastPullToken,
    });
    state.pushAdvancedDuringSync = false;
  } else {
    return false;
  }
  return true;
}

function pullCaptureValid(state: ConsumerState, step: Record<string, unknown>): boolean {
  if (step.pullId === undefined) {
    return true;
  }
  const capture = state.toastPullCaptures.get(stringOf(step.pullId, "step.pullId"));
  return (
    capture !== undefined &&
    capture.generation === state.generation &&
    state.pendingToastPullToken !== null &&
    capture.token === state.pendingToastPullToken
  );
}

function applySyncStep(state: ConsumerState, step: Record<string, unknown>, kind: string): void {
  if (!gateStep(state, step, kind)) {
    return;
  }
  if (kind === "pushAutoFit") {
    applyAutoFitPush(state, parseAutoFitSnapshot(step.snapshot));
  } else if (kind === "pullAutoFit") {
    applyAutoFitPull(state, parseAutoFitSnapshot(step.snapshot));
  } else if (kind === "pushToast") {
    applyToastPush(state, parseAutoFitToastSnapshot(step.snapshot));
  } else if (kind === "pullToast") {
    if (!pullCaptureValid(state, step)) {
      state.droppedOldSubPull += 1;
      return;
    }
    applyToastPull(state, step.snapshot === null ? null : parseAutoFitToastSnapshot(step.snapshot));
  }
}

function applyStep(state: ConsumerState, value: unknown): void {
  const step = recordOf(value, "step");
  const kind = stringOf(step.kind, "step.kind");
  if (applySubscribeStep(state, step, kind)) {
    return;
  }
  if (kind === "markUnavailable") {
    state.available = false;
    state.autoFit = null;
    state.toast = null;
    state.pendingUndo = null;
    state.pendingToastPullToken = null;
    state.pushAdvancedDuringSync = false;
  } else if (kind === "tick") {
    state.nowMs = uIntOf(step.nowMs, "step.nowMs");
  } else if (kind === "clickUndo") {
    handleClickUndo(state, step);
  } else if (kind === "undoResponse") {
    handleUndoResponse(state, step);
  } else if (["pushAutoFit", "pullAutoFit", "pushToast", "pullToast"].includes(kind)) {
    applySyncStep(state, step, kind);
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
