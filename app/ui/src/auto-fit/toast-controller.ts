// 撤销提示控制器（#171）：把后端推送、拉取与命令响应收敛成提示窗要画的一种状态。
// 与框架无关，React 组件只订阅 view。规则来自 77 号契约 M3a 增补：
// - 判序与参考状态机共用 decideToast，只按 (sessionId, toastSeq, revision)；
// - 本地定时隐藏绑定 (toastId, revision, expiresAtMs)，旧定时器不误隐藏已延长的提示；
// - 命令响应 toast 为 null 时只清除它所针对的那一轮，不误擦更新的提示；
// - 只有用户点击才发 undo / open_main_for_undo；本控制器从不请求聚焦或激活窗口。
import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import { decideToast, highWaterOf, type ToastHighWater } from "../ipc/m3a-auto-fit-ordering";
import type {
  AutoFitFailureCategory,
  AutoFitHoldAction,
  AutoFitToastSnapshot,
  FittedSize,
} from "../ipc/m3a-auto-fit-shapes";
import type { Unsubscribe } from "../ipc/client";

/** 提示窗此刻该画的内容。 */
export type ToastView =
  | { kind: "hidden" }
  | { kind: "shown"; toastId: string; fittedSize: FittedSize | null; undoPending: boolean }
  | { kind: "undone"; toastId: string; leaving: boolean }
  | { kind: "failed"; toastId: string; category: AutoFitFailureCategory; openPending: boolean };

export interface ToastControllerDeps {
  client: AutoFitToastClient;
  /** 本地时钟（Unix 毫秒），只用来判断截止时刻是否已到，不用于判序。 */
  now?: () => number;
  /** 定时器，返回取消函数。 */
  setTimer?: (callback: () => void, delayMs: number) => () => void;
  /** “已撤销”停留时长（ADR 0010：1 秒后淡出）。 */
  undoneHoldMs?: number;
  /** 淡出时长；减少动画时为 0。传函数时每次淡出前现取，跟随系统设置变化。 */
  fadeMs?: number | (() => number);
  /** 命令失败（网络/契约错误）的报告口，不含负载内容。 */
  onError?: (operation: string, error: unknown) => void;
}

interface Target {
  toastId: string;
  toastSeq: number;
}

function defaultTimer(callback: () => void, delayMs: number): () => void {
  const handle = setTimeout(callback, delayMs);
  return () => clearTimeout(handle);
}

export class AutoFitToastController {
  private readonly client: AutoFitToastClient;
  private readonly now: () => number;
  private readonly setTimer: (callback: () => void, delayMs: number) => () => void;
  private readonly undoneHoldMs: number;
  private readonly fadeMs: () => number;
  private readonly onError: (operation: string, error: unknown) => void;

  private toast: AutoFitToastSnapshot | null = null;
  private high: ToastHighWater | null = null;
  private pullPending = false;
  private pushAdvancedDuringSync = false;
  /** 本地截止定时器已触发并隐藏的修订；新修订到来即失效。 */
  private hiddenByTimerRevision: number | null = null;
  private cancelExpiry: (() => void) | null = null;

  private undoTarget: Target | null = null;
  private openTarget: Target | null = null;
  private undone: { toastId: string; leaving: boolean; done: boolean } | null = null;
  private cancelUndone: (() => void) | null = null;

  private pointerInside = false;
  private hoverWanted: AutoFitHoldAction | null = null;
  private hoverInFlight = false;
  /** 同一意图因修订变化被判 stale 后最多补发一次，防止异常情况下空转。 */
  private hoverRetried = false;

  private unsubscribe: Unsubscribe | null = null;
  private disposed = false;
  private readonly listeners = new Set<(view: ToastView) => void>();
  private lastView: ToastView = { kind: "hidden" };

  constructor(deps: ToastControllerDeps) {
    this.client = deps.client;
    this.now = deps.now ?? (() => Date.now());
    this.setTimer = deps.setTimer ?? defaultTimer;
    this.undoneHoldMs = deps.undoneHoldMs ?? 1000;
    const fadeMs = deps.fadeMs ?? 220;
    this.fadeMs = typeof fadeMs === "function" ? fadeMs : () => fadeMs;
    this.onError =
      deps.onError ??
      ((operation) => {
        console.warn("撤销提示命令失败", operation);
      });
  }

  /** 先订阅再拉取：拉取期间推送已推进时，拉回的 null 不得擦掉推送结果。 */
  async start(): Promise<void> {
    const unsubscribe = await this.client.onToastChanged((toast) => this.applyPush(toast));
    if (this.disposed) {
      unsubscribe();
      return;
    }
    this.unsubscribe = unsubscribe;
    this.pullPending = true;
    this.pushAdvancedDuringSync = false;
    try {
      const response = await this.client.getToastState();
      if (!this.disposed) {
        this.applyPull(response.toast);
      }
    } catch (error) {
      this.pullPending = false;
      this.onError("get_auto_fit_toast_state", error);
    }
  }

  dispose(): void {
    this.disposed = true;
    this.unsubscribe?.();
    this.unsubscribe = null;
    this.cancelExpiry?.();
    this.cancelUndone?.();
    this.listeners.clear();
  }

  subscribe(listener: (view: ToastView) => void): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  view(): ToastView {
    return this.lastView;
  }

  // ---- 用户意图 ----

  /** 鼠标进入：请求悬停保活。 */
  pointerEnter(): void {
    this.pointerInside = true;
    this.hoverWanted = "hold";
    this.hoverRetried = false;
    this.pumpHover();
  }

  /** 鼠标离开：请求释放（后端再给 2 秒，且不越过 60 秒硬上限）。 */
  pointerLeave(): void {
    this.pointerInside = false;
    this.hoverWanted = "release";
    this.hoverRetried = false;
    this.pumpHover();
  }

  /** 点“撤销”：只对仍在显示、未到截止的提示发一次，在途期间不重发。 */
  clickUndo(): void {
    const toast = this.toast;
    if (this.lastView.kind !== "shown" || toast === null || this.undoTarget !== null) {
      return;
    }
    if (toast.expiresAtMs === null || this.now() >= toast.expiresAtMs) {
      return;
    }
    const target = { toastId: toast.toastId, toastSeq: toast.toastSeq };
    this.undoTarget = target;
    this.render();
    this.client
      .undoToast({
        sessionId: toast.sessionId,
        toastId: toast.toastId,
        undoToken: toast.undoToken,
        expectedRevision: toast.revision,
      })
      .then(
        (response) => {
          if (this.disposed) {
            return;
          }
          this.undoTarget = null;
          if (response.result === "undone" && response.toast?.toastId === target.toastId) {
            this.markUndone(target.toastId);
          }
          this.applyResponse(response.toast, target);
        },
        (error: unknown) => {
          this.undoTarget = null;
          this.onError("undo_auto_fit_toast", error);
          this.render();
        },
      );
  }

  /** 失败提示上点“打开适窗”：由原生端打开并聚焦主窗撤销处，提示窗本身不激活。 */
  clickOpenMain(): void {
    const toast = this.toast;
    if (this.lastView.kind !== "failed" || toast === null || this.openTarget !== null) {
      return;
    }
    const target = { toastId: toast.toastId, toastSeq: toast.toastSeq };
    this.openTarget = target;
    this.render();
    this.client
      .openMainForUndo({
        sessionId: toast.sessionId,
        toastId: toast.toastId,
        undoToken: toast.undoToken,
        expectedRevision: toast.revision,
      })
      .then(
        (response) => {
          if (this.disposed) {
            return;
          }
          this.openTarget = null;
          this.applyResponse(response.toast, target);
        },
        (error: unknown) => {
          this.openTarget = null;
          this.onError("open_main_for_undo", error);
          this.render();
        },
      );
  }

  // ---- 后端来的快照 ----

  applyPush(incoming: AutoFitToastSnapshot): void {
    if (decideToast(this.high, null, incoming, false) === "accept") {
      this.accept(incoming);
      if (this.pullPending) {
        this.pushAdvancedDuringSync = true;
      }
    }
  }

  applyPull(incoming: AutoFitToastSnapshot | null): void {
    const advanced = this.pullPending && this.pushAdvancedDuringSync;
    this.pullPending = false;
    this.pushAdvancedDuringSync = false;
    if (incoming === null) {
      if (!advanced) {
        this.toast = null;
        this.render();
      }
      return;
    }
    const decision = decideToast(this.high, null, incoming, true);
    if (decision === "accept" || decision === "duplicate") {
      this.accept(incoming);
    }
  }

  private applyResponse(incoming: AutoFitToastSnapshot | null, target: Target): void {
    if (incoming === null) {
      const current = this.toast;
      if (current !== null && current.toastId === target.toastId && current.toastSeq === target.toastSeq) {
        this.toast = null;
      }
      this.render();
      return;
    }
    if (decideToast(this.high, null, incoming, false) === "accept") {
      this.accept(incoming);
    } else {
      this.render();
    }
  }

  private accept(incoming: AutoFitToastSnapshot): void {
    const newRound = this.toast === null || this.toast.toastId !== incoming.toastId;
    this.toast = incoming;
    this.high = highWaterOf(incoming);
    this.hiddenByTimerRevision = null;
    if (newRound) {
      // 新一轮取代旧轮：旧轮的“已撤销”收尾与悬停意图都作废，悬停状态也不继承。
      // 旧卡片卸载时浏览器不发离开事件，继承会让新提示被错误保活到 60 秒（PR #180 审查 3）；
      // 指针真在新卡片上时，下一次移动会触发进入事件，再正常保活。
      this.clearUndone();
      this.resetHover();
    }
    this.armExpiry();
    this.render();
    this.pumpHover();
  }

  // ---- 定时 ----

  private armExpiry(): void {
    this.cancelExpiry?.();
    this.cancelExpiry = null;
    const toast = this.toast;
    if (toast === null || toast.phase !== "shown" || toast.expiresAtMs === null) {
      return;
    }
    const key = { toastId: toast.toastId, revision: toast.revision, expiresAtMs: toast.expiresAtMs };
    this.cancelExpiry = this.setTimer(
      () => this.expiryFired(key),
      Math.max(0, toast.expiresAtMs - this.now()),
    );
  }

  /** 定时器只在三元组仍与当前基线逐项相同时隐藏；任一项变了就是旧定时器，丢弃。 */
  private expiryFired(key: { toastId: string; revision: number; expiresAtMs: number }): void {
    const toast = this.toast;
    if (
      toast !== null &&
      toast.toastId === key.toastId &&
      toast.revision === key.revision &&
      toast.expiresAtMs === key.expiresAtMs
    ) {
      if (this.now() < key.expiresAtMs) {
        // 定时器早到（本地时钟偏差）：按剩余时间重排，不提前隐藏。
        this.armExpiry();
        return;
      }
      this.hiddenByTimerRevision = toast.revision;
      this.render();
    }
  }

  private markUndone(toastId: string): void {
    this.clearUndone();
    const undone = { toastId, leaving: false, done: false };
    this.undone = undone;
    this.cancelUndone = this.setTimer(() => {
      if (this.undone !== undone) {
        return;
      }
      const fadeMs = this.fadeMs();
      if (fadeMs <= 0) {
        undone.done = true;
        this.render();
        return;
      }
      undone.leaving = true;
      this.render();
      this.cancelUndone = this.setTimer(() => {
        if (this.undone === undone) {
          undone.done = true;
          this.render();
        }
      }, fadeMs);
    }, this.undoneHoldMs);
  }

  /** 忘掉指针位置与悬停意图（卡片消失或换轮时调用）。在途请求照常收尾，不再补发。 */
  private resetHover(): void {
    this.pointerInside = false;
    this.hoverWanted = null;
    this.hoverRetried = false;
  }

  private clearUndone(): void {
    this.cancelUndone?.();
    this.cancelUndone = null;
    this.undone = null;
  }

  // ---- 悬停：同一时刻只有一条在途，响应回来后按最新意图补发 ----

  private pumpHover(): void {
    const toast = this.toast;
    const action = this.hoverWanted;
    if (this.hoverInFlight || action === null || toast === null || this.lastView.kind !== "shown") {
      return;
    }
    if ((action === "hold") === toast.held) {
      this.hoverWanted = null;
      return;
    }
    const target = { toastId: toast.toastId, toastSeq: toast.toastSeq };
    this.hoverInFlight = true;
    this.client
      .setToastHold({
        sessionId: toast.sessionId,
        toastId: toast.toastId,
        undoToken: toast.undoToken,
        expectedRevision: toast.revision,
        action,
      })
      .then(
        (response) => {
          this.hoverInFlight = false;
          if (this.disposed) {
            return;
          }
          if (response.result === "stale_state" && this.hoverWanted === action) {
            // 修订已变（例如推送先到）：用回带快照对账后再按意图试一次，避免反复空转。
            const retry = !this.hoverRetried && response.toast !== null && response.toast.phase === "shown";
            this.hoverRetried = true;
            this.hoverWanted = retry ? action : null;
          }
          this.applyResponse(response.toast, target);
          this.pumpHover();
        },
        (error: unknown) => {
          this.hoverInFlight = false;
          this.hoverWanted = null;
          this.onError("set_auto_fit_toast_hold", error);
        },
      );
  }

  // ---- 视图 ----

  private computeView(): ToastView {
    const toast = this.toast;
    if (toast === null) {
      return { kind: "hidden" };
    }
    const undone = this.undone;
    if (undone !== null && undone.toastId === toast.toastId && toast.phase === "consumed") {
      return undone.done ? { kind: "hidden" } : { kind: "undone", toastId: toast.toastId, leaving: undone.leaving };
    }
    if (toast.phase === "consumed" && this.undoTarget?.toastId === toast.toastId) {
      // 后端先推送 consumed、撤销响应后到：响应回来前保持原样（按钮显示处理中），
      // 避免“已撤销”出现前提示闪一下消失。
      return { kind: "shown", toastId: toast.toastId, fittedSize: toast.fittedSize ?? null, undoPending: true };
    }
    if (toast.phase === "undo_failed" && toast.failureCategory !== undefined) {
      return {
        kind: "failed",
        toastId: toast.toastId,
        category: toast.failureCategory,
        openPending: this.openTarget?.toastId === toast.toastId,
      };
    }
    if (
      toast.phase === "shown" &&
      toast.expiresAtMs !== null &&
      this.hiddenByTimerRevision !== toast.revision
    ) {
      return {
        kind: "shown",
        toastId: toast.toastId,
        fittedSize: toast.fittedSize ?? null,
        undoPending: this.undoTarget?.toastId === toast.toastId,
      };
    }
    return { kind: "hidden" };
  }

  private render(): void {
    const next = this.computeView();
    if (next.kind === "hidden") {
      // 卡片已卸载，不会再收到离开事件：不能让残留的“在上面”影响之后的提示。
      this.resetHover();
    }
    if (JSON.stringify(next) === JSON.stringify(this.lastView)) {
      return;
    }
    this.lastView = next;
    for (const listener of [...this.listeners]) {
      listener(next);
    }
  }
}
