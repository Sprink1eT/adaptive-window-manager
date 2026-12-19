import type { AutoFitToastHold } from "../ipc/m3a-auto-fit-shapes";
import { ToastControllerBase, type CountdownSource, type ToastView, type RetainedView } from "./toast-controller-base";

export abstract class ToastControllerView extends ToastControllerBase {
  protected computeRetained(): readonly RetainedView[] {
    return this.retained.map(
      (entry): RetainedView =>
        entry.kind === "failed" && entry.snapshot.failureCategory !== undefined
          ? {
              kind: "failed",
              toastId: entry.snapshot.toastId,
              category: entry.snapshot.failureCategory,
              openPending: entry.openPending,
              sendFailed: entry.sendFailed,
            }
          : withCountdown({ kind: "superseded", toastId: entry.snapshot.toastId }, entry.timeline, entry.lifetimeMs),
    );
  }

  // ---- 视图 ----

  protected computeView(): ToastView {
    const toast = this.toast;
    if (toast === null) {
      return { kind: "hidden" };
    }
    if (this.closedIds.has(toast.toastId) || (toast.phase === "undo_failed" && toast.dismissed === true)) {
      return { kind: "hidden" };
    }
    const undone = this.undone;
    if (undone !== null && undone.toastId === toast.toastId && toast.phase === "consumed") {
      return undone.done ? { kind: "hidden" } : { kind: "undone", toastId: toast.toastId, leaving: undone.leaving };
    }
    const sendFailed = (command: "undo" | "open_main") =>
      this.sendFailure !== null &&
      this.sendFailure.command === command &&
      this.sendFailure.toastId === toast.toastId &&
      this.sendFailure.revision === toast.revision;
    if (toast.phase === "consumed" && this.undoTarget?.toastId === toast.toastId) {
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
        openPending: this.openTarget?.toastId === toast.toastId,
        sendFailed: sendFailed("open_main"),
      };
    }
    if (
      toast.phase === "shown" &&
      toast.expiresAtMs !== null &&
      // 本地已到截止就不画：迟到或拉取来的过期快照一帧都不闪（PR #180 审查补充）。
      this.now() < toast.expiresAtMs &&
      this.hiddenByTimerRevision !== toast.revision
    ) {
      return withCountdown(
        {
          kind: "shown",
          toastId: toast.toastId,
          fittedSize: toast.fittedSize ?? null,
          undoPending: this.undoTarget?.toastId === toast.toastId,
          sendFailed: sendFailed("undo"),
        },
        { expiresAtMs: toast.expiresAtMs, hold: toast.hold ?? null },
        toast.lifetimeMs,
      );
    }
    return { kind: "hidden" };
  }

  protected render(): void {
    this.notifyHeight();
    const next = this.computeView();
    if (next.kind === "hidden") {
      // 卡片已卸载，不会再收到离开事件：不能让残留的“在上面”影响之后的提示。
      this.resetHover();
    }
    const retained = this.computeRetained();
    const retainedChanged = JSON.stringify(retained) !== JSON.stringify(this.retainedCache);
    if (retainedChanged) {
      this.retainedCache = retained;
    }
    if (!retainedChanged && JSON.stringify(next) === JSON.stringify(this.lastView) && this.synced === this.lastSynced) {
      return;
    }
    this.lastView = next;
    this.lastSynced = this.synced;
    this.armLease();
    for (const listener of [...this.listeners]) {
      listener(next);
    }
  }
}

/** 快照带 lifetimeMs 时给视图附上倒计时数据；没有就不画条。 */
function withCountdown<T extends object>(
  view: T,
  timeline: { expiresAtMs: number | null; hold: AutoFitToastHold | null } | null,
  lifetimeMs: number | undefined,
): T & { countdown?: CountdownSource } {
  if (timeline === null || timeline.expiresAtMs === null || lifetimeMs === undefined) {
    return view;
  }
  return { ...view, countdown: { lifetimeMs, expiresAtMs: timeline.expiresAtMs, hold: timeline.hold } };
}
