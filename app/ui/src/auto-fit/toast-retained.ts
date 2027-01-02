// 叠放中保留的较早提示队列（ADR 0011 第 3 节）：负责淘汰、定时清理与失败保留态更新。
import type { AutoFitToastSnapshot } from "../ipc/m3a-auto-fit-shapes";
import { MAX_STACKED_TOASTS, type RetainedView } from "./toast-types";

export interface RetainedEntry {
  snapshot: AutoFitToastSnapshot;
  kind: "superseded" | "failed";
  cancelTimer: (() => void) | null;
  openPending: boolean;
  sendFailed: boolean;
}

export class RetainedStack {
  private entries: RetainedEntry[] = [];

  constructor(
    private readonly now: () => number,
    private readonly setTimer: (callback: () => void, delayMs: number) => () => void,
    private readonly onChanged: () => void,
  ) {}

  findFailed(toastId: string): RetainedEntry | undefined {
    return this.entries.find((item) => item.kind === "failed" && item.snapshot.toastId === toastId);
  }

  /**
   * 把被取代的一轮转成保留的旧提示。失败保留态一律保留；正在显示的普通提示保留到它自己的截止时刻；
   * 已到期、已撤销收尾或本来就没显示的不保留。
   */
  retire(old: AutoFitToastSnapshot, wasVisible: boolean, terminal: AutoFitToastSnapshot | null): void {
    if (this.entries.some((entry) => entry.snapshot.toastId === old.toastId)) {
      return;
    }
    if (old.phase === "undo_failed" && old.failureCategory !== undefined) {
      this.entries.push({
        snapshot: old,
        kind: "failed",
        cancelTimer: null,
        openPending: false,
        sendFailed: false,
      });
      return;
    }
    const deadline = old.expiresAtMs;
    if (!wasVisible || old.phase !== "shown" || deadline === null || this.now() >= deadline) {
      return;
    }
    const entry: RetainedEntry = {
      snapshot: terminal ?? old,
      kind: "superseded",
      cancelTimer: null,
      openPending: false,
      sendFailed: false,
    };
    // 截止时刻取被取代前看到的那一版；悬停不再延长（这张卡片不发 hold）。
    entry.cancelTimer = this.setTimer(
      () => {
        entry.cancelTimer = null;
        this.entries = this.entries.filter((item) => item !== entry);
        this.onChanged();
      },
      Math.max(0, deadline - this.now()),
    );
    this.entries.push(entry);
  }

  /** 给即将显示的 incoming 条腾位：超出上限时移出最旧的非失败提示；全是失败保留态时不移。 */
  evictFor(incoming: number): void {
    while (this.entries.length + incoming > MAX_STACKED_TOASTS) {
      const index = this.entries.findIndex((entry) => entry.kind === "superseded");
      if (index < 0) {
        return;
      }
      this.entries[index].cancelTimer?.();
      this.entries.splice(index, 1);
    }
  }

  /** 仅分流同会话同轮的失败卡。已取代的卡可能仍是当前水位，推送须照常判序并唤醒测量。 */
  update(incoming: AutoFitToastSnapshot): boolean {
    const entry = this.entries.find(
      ({ kind, snapshot }) =>
        kind === "failed" &&
        snapshot.sessionId === incoming.sessionId &&
        snapshot.toastId === incoming.toastId &&
        snapshot.toastSeq === incoming.toastSeq,
    );
    if (entry === undefined) {
      return false;
    }
    if (incoming.revision <= entry.snapshot.revision) {
      return true;
    }
    if (incoming.phase === "undo_failed" && incoming.failureCategory !== undefined) {
      entry.snapshot = incoming;
      entry.sendFailed = false;
    } else if (incoming.phase !== "shown") {
      this.entries = this.entries.filter((item) => item !== entry);
    }
    return true;
  }

  views(): readonly RetainedView[] {
    return this.entries.map(
      (entry): RetainedView =>
        entry.kind === "failed" && entry.snapshot.failureCategory !== undefined
          ? {
              kind: "failed",
              toastId: entry.snapshot.toastId,
              category: entry.snapshot.failureCategory,
              openPending: entry.openPending,
              sendFailed: entry.sendFailed,
            }
          : { kind: "superseded", toastId: entry.snapshot.toastId },
    );
  }

  clear(): void {
    for (const entry of this.entries) {
      entry.cancelTimer?.();
    }
    this.entries = [];
  }
}
