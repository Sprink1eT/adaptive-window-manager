// M3a 消费端参考状态机（仅供 *.test.ts 导入，不被任何生产适配器引用）：
// 本地订阅代次、拉取同步令牌、本地时钟、悬停/撤销/开主窗待发意图、
// 高水位与丢弃计数只存在于此，不上线缆。与 Rust 侧 state_machine 子模块对应。
import {
  parseAutoFitSnapshot,
  parseAutoFitToastSnapshot,
  type AutoFitHoldAction,
  type AutoFitSnapshot,
  type AutoFitToastSnapshot,
} from "./m3a-auto-fit-mirror";
import { fail, recordOf, stringOf, uIntOf } from "./primitives";

export { consumerView } from "./m3a-auto-fit-consumer-view";
import {
  handleClickOpenMain,
  handleClickUndo,
  handleHoverResponse,
  handleMouseEnter,
  handleMouseLeave,
  handleOpenMainResponse,
  handleTimerFire,
  handleUndoResponse,
} from "./m3a-auto-fit-consumer-intents";

interface ToastHighWater {
  sessionId: string;
  toastId: string;
  toastSeq: number;
  revision: number;
  terminal: boolean;
}

export interface PendingUndo {
  toastId: string;
  toastSeq: number;
}

export interface ConsumerState {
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
  pendingHover: (PendingUndo & { action: AutoFitHoldAction }) | null;
  pendingOpenMain: PendingUndo | null;
  hiddenByTimerRevision: number | null;
  pendingToastPullToken: number | null;
  toastPullTokenCounter: number;
  toastPullCaptures: Map<string, { generation: number; token: number }>;
  pushAdvancedDuringSync: boolean;
  lastUndoResult: string | null;
  lastHoverResult: string | null;
  lastOpenMainResult: string | null;
  ignoredClicks: number;
  ignoredStaleTimer: number;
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

export function freshState(): ConsumerState {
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
    pendingHover: null,
    pendingOpenMain: null,
    hiddenByTimerRevision: null,
    pendingToastPullToken: null,
    toastPullTokenCounter: 0,
    toastPullCaptures: new Map(),
    pushAdvancedDuringSync: false,
    lastUndoResult: null,
    lastHoverResult: null,
    lastOpenMainResult: null,
    ignoredClicks: 0,
    ignoredStaleTimer: 0,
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
  state.pendingHover = null;
  state.pendingOpenMain = null;
  state.hiddenByTimerRevision = null;
  state.pendingToastPullToken = null;
  state.pushAdvancedDuringSync = false;
  state.toastPullCaptures.clear();
  state.liveListenerGenerations = [generation];
}

type Decision = "accept" | "duplicate" | "stale" | "wrong-session" | "resurrect";

function knownSessionId(state: ConsumerState): string | null {
  return state.toastHighWater?.sessionId ?? state.autoFitHighWater?.sessionId ?? null;
}

export function considerToast(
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

export function updateToastHighWater(state: ConsumerState, incoming: AutoFitToastSnapshot): void {
  state.toastHighWater = {
    sessionId: incoming.sessionId,
    toastId: incoming.toastId,
    toastSeq: incoming.toastSeq,
    revision: incoming.revision,
    terminal: incoming.phase !== "shown",
  };
  state.toast = incoming;
  state.hiddenByTimerRevision = null;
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

export function gateStep(state: ConsumerState, step: Record<string, unknown>, kind: string): boolean {
  if (!state.available) {
    state.droppedWhileUnavailable += 1;
    return false;
  }
  if (sourceGeneration(step) !== state.generation) {
    if (kind === "pushAutoFit") {
      state.droppedOldSubAutoFitPush += 1;
    } else if (kind === "pushToast") {
      state.droppedOldSubToastPush += 1;
    } else if (["undoResponse", "hoverResponse", "openMainResponse"].includes(kind)) {
      state.droppedStaleUndoResponse += 1;
    } else {
      state.droppedOldSubPull += 1;
    }
    return false;
  }
  return true;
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

export function applyStep(state: ConsumerState, value: unknown): void {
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
    state.pendingHover = null;
    state.pendingOpenMain = null;
    state.hiddenByTimerRevision = null;
    state.pendingToastPullToken = null;
    state.pushAdvancedDuringSync = false;
  } else if (kind === "tick") {
    state.nowMs = uIntOf(step.nowMs, "step.nowMs");
  } else if (kind === "clickUndo") {
    handleClickUndo(state, step);
  } else if (kind === "mouseEnter") {
    handleMouseEnter(state, step);
  } else if (kind === "mouseLeave") {
    handleMouseLeave(state, step);
  } else if (kind === "clickOpenMain") {
    handleClickOpenMain(state, step);
  } else if (kind === "timerFire") {
    handleTimerFire(state, step);
  } else if (kind === "undoResponse") {
    handleUndoResponse(state, step);
  } else if (kind === "hoverResponse") {
    handleHoverResponse(state, step);
  } else if (kind === "openMainResponse") {
    handleOpenMainResponse(state, step);
  } else if (["pushAutoFit", "pullAutoFit", "pushToast", "pullToast"].includes(kind)) {
    applySyncStep(state, step, kind);
  } else {
    fail(`step.kind:${kind}`);
  }
}
