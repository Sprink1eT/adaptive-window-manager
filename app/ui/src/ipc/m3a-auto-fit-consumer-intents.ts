// M3a 消费端意图处理（仅供测试）：撤销/悬停/开主窗响应与本地点击、
// 鼠标进入离开、定时器触发，与 Rust 侧 state_machine/intents 对应。
import {
  parseOpenMainForUndoResponse,
  parseSetAutoFitToastHoldResponse,
  parseUndoAutoFitToastResponse,
  type AutoFitToastSnapshot,
} from "./m3a-auto-fit-shapes";
import {
  considerToast,
  gateStep,
  updateToastHighWater,
  type ConsumerState,
  type PendingUndo,
} from "./m3a-auto-fit-consumer";
import { stringOf, uIntOf } from "./primitives";

function applyResponseToast(
  state: ConsumerState,
  incoming: AutoFitToastSnapshot | null,
  target: PendingUndo | null,
): void {
  if (incoming === null) {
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
  if (considerToast(state, incoming, false) === "accept") {
    updateToastHighWater(state, incoming);
  } else {
    state.droppedStaleToastResponseSnapshot += 1;
  }
}

export function handleUndoResponse(state: ConsumerState, step: Record<string, unknown>): void {
  if (!gateStep(state, step, "undoResponse")) {
    return;
  }
  const target = state.pendingUndo;
  const response = parseUndoAutoFitToastResponse(step.response);
  state.pendingUndo = null;
  state.lastUndoResult = response.result;
  applyResponseToast(state, response.toast, target);
}

export function handleHoverResponse(state: ConsumerState, step: Record<string, unknown>): void {
  if (!gateStep(state, step, "hoverResponse")) {
    return;
  }
  const target = state.pendingHover;
  const response = parseSetAutoFitToastHoldResponse(step.response);
  state.pendingHover = null;
  state.lastHoverResult = response.result;
  applyResponseToast(state, response.toast, target);
}

export function handleOpenMainResponse(state: ConsumerState, step: Record<string, unknown>): void {
  if (!gateStep(state, step, "openMainResponse")) {
    return;
  }
  const target = state.pendingOpenMain;
  const response = parseOpenMainForUndoResponse(step.response);
  state.pendingOpenMain = null;
  state.lastOpenMainResult = response.result;
  applyResponseToast(state, response.toast, target);
}

function shownToast(state: ConsumerState): AutoFitToastSnapshot | null {
  const toast = state.toast;
  return toast !== null && toast.phase === "shown" ? toast : null;
}

export function handleMouseEnter(state: ConsumerState, step: Record<string, unknown>): void {
  state.nowMs = uIntOf(step.nowMs, "step.nowMs");
  const toast = shownToast(state);
  if (state.available && toast !== null && !toast.held) {
    state.pendingHover = { toastId: toast.toastId, toastSeq: toast.toastSeq, action: "hold" };
  } else {
    state.ignoredClicks += 1;
  }
}

export function handleMouseLeave(state: ConsumerState, step: Record<string, unknown>): void {
  state.nowMs = uIntOf(step.nowMs, "step.nowMs");
  const toast = shownToast(state);
  if (state.available && toast !== null) {
    state.pendingHover = { toastId: toast.toastId, toastSeq: toast.toastSeq, action: "release" };
  } else {
    state.ignoredClicks += 1;
  }
}

export function handleClickOpenMain(state: ConsumerState, step: Record<string, unknown>): void {
  state.nowMs = uIntOf(step.nowMs, "step.nowMs");
  const toast = state.toast;
  if (state.available && toast !== null && toast.phase === "undo_failed" && state.pendingOpenMain === null) {
    state.pendingOpenMain = { toastId: toast.toastId, toastSeq: toast.toastSeq };
  } else {
    state.ignoredClicks += 1;
  }
}

export function handleTimerFire(state: ConsumerState, step: Record<string, unknown>): void {
  state.nowMs = uIntOf(step.nowMs, "step.nowMs");
  const toast = state.toast;
  const matches =
    toast !== null &&
    toast.toastId === stringOf(step.toastId, "step.toastId") &&
    toast.revision === uIntOf(step.revision, "step.revision") &&
    toast.expiresAtMs === step.expiresAtMs;
  if (matches) {
    state.hiddenByTimerRevision = toast.revision;
  } else {
    state.ignoredStaleTimer += 1;
  }
}

export function handleClickUndo(state: ConsumerState, step: Record<string, unknown>): void {
  state.nowMs = uIntOf(step.nowMs, "step.nowMs");
  const toast = state.toast;
  if (
    state.available &&
    toast !== null &&
    toast.phase === "shown" &&
    toast.expiresAtMs !== null &&
    state.nowMs < toast.expiresAtMs &&
    state.pendingUndo === null
  ) {
    state.pendingUndo = { toastId: toast.toastId, toastSeq: toast.toastSeq };
  } else {
    state.ignoredClicks += 1;
  }
}
