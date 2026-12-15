// M3a 消费端参考状态机视图（仅供测试）：把内部状态投影为断言视图。
import type { ConsumerState } from "./m3a-auto-fit-consumer";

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

export function consumerView(state: ConsumerState): Record<string, unknown> {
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
    held: toast?.held ?? null,
    expiresAtMs: toast?.expiresAtMs ?? null,
    fittedSize: toast?.fittedSize ?? null,
    failureCategory: toast?.failureCategory ?? null,
    promptVisible:
      state.available &&
      toast !== null &&
      (toast.phase === "undo_failed" ||
        (toast.phase === "shown" &&
          toast.expiresAtMs !== null &&
          state.nowMs < toast.expiresAtMs &&
          state.hiddenByTimerRevision !== toast.revision)),
    pendingUndoToastId: state.pendingUndo?.toastId ?? null,
    pendingHoverAction: state.pendingHover?.action ?? null,
    pendingOpenMainToastId: state.pendingOpenMain?.toastId ?? null,
    pushAdvancedDuringSync: state.pushAdvancedDuringSync,
    lastUndoResult: state.lastUndoResult,
    lastHoverResult: state.lastHoverResult,
    lastOpenMainResult: state.lastOpenMainResult,
    ignoredClicks: state.ignoredClicks,
    ignoredStaleTimer: state.ignoredStaleTimer,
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
