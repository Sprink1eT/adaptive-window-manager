// 撤销提示本地定时器管理：截止隐藏、已撤销停留/淡出与同步重试。
import type { AutoFitToastSnapshot } from "../ipc/m3a-auto-fit-shapes";
import { SYNC_RETRY_DELAYS_MS, type UndoneState } from "./toast-types";

export class ToastTimers {
  private syncRetries = 0;
  private cancelSyncRetry: (() => void) | null = null;
  private hiddenByTimerRev: number | null = null;
  private cancelExpiry: (() => void) | null = null;
  private undoneState: UndoneState | null = null;
  private cancelUndone: (() => void) | null = null;

  constructor(
    private readonly now: () => number,
    private readonly setTimer: (callback: () => void, delayMs: number) => () => void,
    private readonly undoneHoldMs: number,
    private readonly fadeMs: () => number,
    private readonly onChanged: () => void,
  ) {}

  hiddenByTimerRevision(): number | null {
    return this.hiddenByTimerRev;
  }

  undone(): UndoneState | null {
    return this.undoneState;
  }

  clearHiddenByTimer(): void {
    this.hiddenByTimerRev = null;
  }

  scheduleSyncRetry(canRetry: () => boolean, run: () => void, onExhausted: () => void): void {
    if (!canRetry()) {
      return;
    }
    const delay = SYNC_RETRY_DELAYS_MS[this.syncRetries];
    if (delay === undefined) {
      onExhausted();
      return;
    }
    this.syncRetries += 1;
    this.cancelSyncRetry = this.setTimer(() => {
      this.cancelSyncRetry = null;
      run();
    }, delay);
  }

  armExpiry(toast: AutoFitToastSnapshot | null, currentToast: () => AutoFitToastSnapshot | null): void {
    this.cancelExpiry?.();
    this.cancelExpiry = null;
    if (toast === null || toast.phase !== "shown" || toast.expiresAtMs === null) {
      return;
    }
    const key = { toastId: toast.toastId, revision: toast.revision, expiresAtMs: toast.expiresAtMs };
    this.cancelExpiry = this.setTimer(() => {
      const current = currentToast();
      if (
        current !== null &&
        current.toastId === key.toastId &&
        current.revision === key.revision &&
        current.expiresAtMs === key.expiresAtMs
      ) {
        if (this.now() < key.expiresAtMs) {
          // 定时器早到（本地时钟偏差）：按剩余时间重排，不提前隐藏。
          this.armExpiry(current, currentToast);
          return;
        }
        this.hiddenByTimerRev = current.revision;
        this.onChanged();
      }
    }, Math.max(0, toast.expiresAtMs - this.now()));
  }

  markUndone(toastId: string): void {
    this.clearUndone();
    const undone: UndoneState = { toastId, leaving: false, done: false };
    this.undoneState = undone;
    this.cancelUndone = this.setTimer(() => {
      if (this.undoneState !== undone) {
        return;
      }
      const fadeMs = this.fadeMs();
      if (fadeMs <= 0) {
        undone.done = true;
        this.onChanged();
        return;
      }
      undone.leaving = true;
      this.onChanged();
      this.cancelUndone = this.setTimer(() => {
        if (this.undoneState === undone) {
          undone.done = true;
          this.onChanged();
        }
      }, fadeMs);
    }, this.undoneHoldMs);
  }

  clearUndone(): void {
    this.cancelUndone?.();
    this.cancelUndone = null;
    this.undoneState = null;
  }

  resetForSession(): void {
    this.hiddenByTimerRev = null;
    this.cancelExpiry?.();
    this.cancelExpiry = null;
    this.clearUndone();
  }

  dispose(): void {
    this.cancelSyncRetry?.();
    this.cancelSyncRetry = null;
    this.cancelExpiry?.();
    this.cancelExpiry = null;
    this.cancelUndone?.();
    this.cancelUndone = null;
  }
}
