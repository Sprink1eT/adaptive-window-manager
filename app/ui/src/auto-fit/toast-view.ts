// 纯函数：由当前提示快照与本地瞬态推导 ToastView。
import type { AutoFitToastSnapshot } from "../ipc/m3a-auto-fit-shapes";
import type { SendFailure, Target, ToastView, UndoneState } from "./toast-types";

export interface ToastViewInput {
  toast: AutoFitToastSnapshot | null;
  undone: UndoneState | null;
  undoTarget: Target | null;
  openTarget: Target | null;
  sendFailure: SendFailure | null;
  hiddenByTimerRevision: number | null;
  nowMs: number;
}

export function computeToastView(input: ToastViewInput): ToastView {
  const { toast, undone, undoTarget, openTarget, sendFailure, hiddenByTimerRevision, nowMs } = input;
  if (toast === null) {
    return { kind: "hidden" };
  }
  if (undone !== null && undone.toastId === toast.toastId && toast.phase === "consumed") {
    return undone.done ? { kind: "hidden" } : { kind: "undone", toastId: toast.toastId, leaving: undone.leaving };
  }
  const hasSendFailure = (command: "undo" | "open_main") =>
    sendFailure !== null &&
    sendFailure.command === command &&
    sendFailure.toastId === toast.toastId &&
    sendFailure.revision === toast.revision;
  if (toast.phase === "consumed" && undoTarget?.toastId === toast.toastId) {
    // 后端先推送 consumed、撤销响应后到：响应回来前保持原样（按钮显示处理中），
    // 避免“已撤销”出现前提示闪一下消失。
    return {
      kind: "shown",
      toastId: toast.toastId,
      fittedSize: toast.fittedSize ?? null,
      undoPending: true,
      sendFailed: false,
    };
  }
  if (toast.phase === "undo_failed" && toast.failureCategory !== undefined) {
    return {
      kind: "failed",
      toastId: toast.toastId,
      category: toast.failureCategory,
      openPending: openTarget?.toastId === toast.toastId,
      sendFailed: hasSendFailure("open_main"),
    };
  }
  if (
    toast.phase === "shown" &&
    toast.expiresAtMs !== null &&
    // 本地已到截止就不画：迟到或拉取来的过期快照一帧都不闪（PR #180 审查补充）。
    nowMs < toast.expiresAtMs &&
    hiddenByTimerRevision !== toast.revision
  ) {
    return {
      kind: "shown",
      toastId: toast.toastId,
      fittedSize: toast.fittedSize ?? null,
      undoPending: undoTarget?.toastId === toast.toastId,
      sendFailed: hasSendFailure("undo"),
    };
  }
  return { kind: "hidden" };
}
