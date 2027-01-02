// 撤销提示控制器（#171）：把后端推送、拉取与命令响应收敛成提示窗要画的一种状态。
// 与框架无关，React 组件只订阅 view。规则来自 77 号契约 M3a 增补：
// - 判序与参考状态机共用 decideToast，只按 (sessionId, toastSeq, revision)；
// - 本地定时、叠放队列、悬停保活与空面报告分别委托对应子模块；
// - 命令响应 toast 为 null 时只清除它所针对的那一轮，不误擦更新的提示；
// - 只有用户点击才发 undo / open_main_for_undo；本控制器从不请求聚焦或激活窗口。
import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import { decideToast, highWaterOf, type ToastHighWater } from "../ipc/m3a-auto-fit-ordering";
import type { AutoFitHoldAction, AutoFitToastSnapshot } from "../ipc/m3a-auto-fit-shapes";
import type { Unsubscribe } from "../ipc/client";
import type { ToastHeightBaseline } from "./toast-height-reporter";
import { ToastHoverTracker } from "./toast-hover";
import { RetainedStack } from "./toast-retained";
import { SurfaceEmptyReporter } from "./toast-surface";
import { ToastTimers } from "./toast-timers";
import {
  defaultTimer,
  isToastSurfaceEmpty,
  MAX_STACKED_TOASTS,
  sameMark,
  sameRetainedViews,
  sameToastView,
  SYNC_RETRY_DELAYS_MS,
  type RetainedView,
  type SendFailure,
  type SurfaceMark,
  type Target,
  type ToastControllerDeps,
  type ToastView,
} from "./toast-types";
import { computeToastView } from "./toast-view";

export {
  isToastSurfaceEmpty,
  MAX_STACKED_TOASTS,
  SYNC_RETRY_DELAYS_MS,
  type RetainedView,
  type ToastControllerDeps,
  type ToastView,
};

export class AutoFitToastController {
  private readonly client: AutoFitToastClient;
  private readonly now: () => number;
  private readonly onError: (operation: string, error: unknown) => void;
  private readonly retained: RetainedStack;
  private readonly hover: ToastHoverTracker;
  private readonly surface: SurfaceEmptyReporter;
  private readonly timers: ToastTimers;

  private toast: AutoFitToastSnapshot | null = null;
  private high: ToastHighWater | null = null;
  private pullPending = false;
  private synced = false;
  private pushAdvancedDuringSync = false;

  private undoTarget: Target | null = null;
  private openTarget: Target | null = null;
  private sendFailure: SendFailure | null = null;

  private sessionEpoch = 0;
  private reconcileToken = 0;
  private reconcilePending = false;
  private wrongSessionPushDuringReconcile = false;

  private surfaceEpoch: string | null = null;
  private epochHasSnapshot = false;
  private pushWake = 0;
  private readonly retiredSessions = new Set<string>();
  private readonly heightListeners = new Set<() => void>();
  private unsubscribe: Unsubscribe | null = null;
  private disposed = false;
  private readonly listeners = new Set<(view: ToastView) => void>();
  private presentation: Readonly<{ view: ToastView; retained: readonly RetainedView[]; synced: boolean }> = {
    view: { kind: "hidden" },
    retained: [],
    synced: false,
  };

  constructor(deps: ToastControllerDeps) {
    this.client = deps.client;
    this.now = deps.now ?? (() => Date.now());
    const setTimer = deps.setTimer ?? defaultTimer;
    const fadeMs = deps.fadeMs ?? 220;
    const resolveFadeMs = typeof fadeMs === "function" ? fadeMs : () => fadeMs;
    this.onError =
      deps.onError ??
      ((operation) => {
        console.warn("撤销提示命令失败", operation);
      });
    this.retained = new RetainedStack(this.now, setTimer, () => this.render());
    this.hover = new ToastHoverTracker(this.client);
    this.surface = new SurfaceEmptyReporter(this.client);
    this.timers = new ToastTimers(this.now, setTimer, deps.undoneHoldMs ?? 1000, resolveFadeMs, () => this.render());
  }

  /** 先订阅再拉取：拉取期间推送已推进时，拉回的 null 不得擦掉推送结果。 */
  async start(): Promise<void> {
    await this.syncOnce();
  }

  private async syncOnce(): Promise<void> {
    if (this.disposed) {
      return;
    }
    if (this.unsubscribe === null) {
      let unsubscribe: () => void;
      try {
        unsubscribe = await this.client.onToastChanged((toast) => this.applyPush(toast));
      } catch (error) {
        this.onError("subscribe_auto_fit_toast", error);
        this.retrySync();
        return;
      }
      if (this.disposed) {
        unsubscribe();
        return;
      }
      this.unsubscribe = unsubscribe;
    }
    if (this.synced) {
      return;
    }
    this.pullPending = true;
    this.pushAdvancedDuringSync = false;
    const wakeAtPull = this.pushWake;
    try {
      const response = await this.client.getToastState();
      if (!this.disposed) {
        this.adoptEpoch(response.surfaceEpoch, response.toast !== null, wakeAtPull);
        this.applyPull(response.toast);
        this.notifyHeight();
      }
    } catch (error) {
      this.pullPending = false;
      this.onError("get_auto_fit_toast_state", error);
      this.retrySync();
    }
  }

  private retrySync(): void {
    this.timers.scheduleSyncRetry(
      () => !this.disposed && !this.synced,
      () => void this.syncOnce(),
      () => this.onError("sync_retry_exhausted", null),
    );
  }

  dispose(): void {
    this.disposed = true;
    this.timers.dispose();
    this.retained.clear();
    this.unsubscribe?.();
    this.unsubscribe = null;
    this.listeners.clear();
    this.heightListeners.clear();
  }

  // ---- #244 高度报告基线 ----

  heightBaseline(): ToastHeightBaseline | null {
    const high = this.high;
    if (this.disposed || this.surfaceEpoch === null || !this.epochHasSnapshot || high === null) {
      return null;
    }
    return {
      surfaceEpoch: this.surfaceEpoch,
      sessionId: high.sessionId,
      lastToastSeq: high.toastSeq,
      lastRevision: high.revision,
      wake: this.pushWake,
    };
  }

  onHeightBaseline(listener: () => void): () => void {
    this.heightListeners.add(listener);
    return () => this.heightListeners.delete(listener);
  }

  repullForHeight(): Promise<void> {
    const high = this.high;
    return this.reconcileSession(
      high === null ? null : { sessionId: high.sessionId, toastSeq: high.toastSeq, revision: high.revision },
    );
  }

  private decide(incoming: AutoFitToastSnapshot): ReturnType<typeof decideToast> {
    return this.retiredSessions.has(incoming.sessionId) ? "stale" : decideToast(this.high, null, incoming, false);
  }

  private adoptEpoch(surfaceEpoch: string | undefined, hasSnapshot: boolean, wakeAtPull: number): void {
    this.surfaceEpoch = surfaceEpoch ?? null;
    this.epochHasSnapshot = hasSnapshot || this.pushWake !== wakeAtPull;
  }

  private notifyHeight(): void {
    for (const listener of [...this.heightListeners]) {
      listener();
    }
  }

  retainedViews(): readonly RetainedView[] {
    return this.presentation.retained;
  }

  clickOpenMainRetained(toastId: string): void {
    const entry = this.retained.findFailed(toastId);
    if (entry === undefined || entry.openPending) {
      return;
    }
    const { snapshot } = entry;
    entry.openPending = true;
    entry.sendFailed = false;
    const epoch = this.sessionEpoch;
    this.render();
    this.client
      .openMainForUndo({
        sessionId: snapshot.sessionId,
        toastId: snapshot.toastId,
        undoToken: snapshot.undoToken,
        expectedRevision: snapshot.revision,
      })
      .then(
        (response) => {
          if (this.disposed || epoch !== this.sessionEpoch) {
            return;
          }
          entry.openPending = false;
          if (response.toast !== null && response.toast.toastId === toastId) {
            this.retained.update(response.toast);
          }
          this.render();
        },
        (error: unknown) => {
          if (this.disposed || epoch !== this.sessionEpoch) {
            return;
          }
          entry.openPending = false;
          entry.sendFailed = true;
          this.onError("open_main_for_undo", error);
          this.render();
        },
      );
  }

  isSynced(): boolean {
    return this.synced;
  }

  subscribe(listener: (view: ToastView) => void): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  view(): ToastView {
    return this.presentation.view;
  }

  readonly snapshot = () => this.presentation;

  inspect(): {
    toast: AutoFitToastSnapshot | null;
    pendingUndoToastId: string | null;
    pendingOpenMainToastId: string | null;
    pendingHoverAction: AutoFitHoldAction | null;
  } {
    return {
      toast: this.toast,
      pendingUndoToastId: this.undoTarget?.toastId ?? null,
      pendingOpenMainToastId: this.openTarget?.toastId ?? null,
      pendingHoverAction: this.hover.pendingAction(),
    };
  }

  surfaceReportState(): { available: boolean; inFlight: boolean } {
    return this.surface.state();
  }

  reportSurfaceEmpty(): void {
    this.surface.markHostEmpty();
    this.tryReportSurfaceEmpty();
  }

  surfaceVisible(): void {
    this.surface.markHostVisible();
  }

  private tryReportSurfaceEmpty(): void {
    this.surface.tryReport(() => ({
      disposed: this.disposed,
      synced: this.synced,
      empty: isToastSurfaceEmpty(this.view(), this.retainedViews()),
      high: this.high,
      epoch: this.sessionEpoch,
      isCurrentEpoch: (epoch) => epoch === this.sessionEpoch,
      isDisposed: () => this.disposed,
      reconcile: (mark) => void this.reconcileSession(mark),
      updateRetained: (incoming) => this.retained.update(incoming),
      decideAccept: (incoming) => this.decide(incoming) === "accept",
      accept: (incoming) => this.accept(incoming),
      render: () => this.render(),
      onError: (operation, error) => this.onError(operation, error),
    }));
  }

  private reconcileSession(sentMark: SurfaceMark | null): Promise<void> {
    const epoch = this.sessionEpoch;
    const token = ++this.reconcileToken;
    this.reconcilePending = true;
    this.wrongSessionPushDuringReconcile = false;
    const wakeAtPull = this.pushWake;
    const epochAtPull = this.surfaceEpoch;
    const sessionAtPull = this.high?.sessionId ?? null;
    return this.client.getToastState().then(
      (pulled): Promise<void> | void => {
        if (this.disposed || epoch !== this.sessionEpoch || token !== this.reconcileToken) {
          return;
        }
        this.reconcilePending = false;
        const epochChanged = epochAtPull !== null && (pulled.surfaceEpoch ?? null) !== epochAtPull;
        this.adoptEpoch(pulled.surfaceEpoch, pulled.toast !== null, wakeAtPull);
        const retiring =
          sentMark !== null && sameMark(this.high, sentMark)
            ? sentMark.sessionId
            : epochChanged && sessionAtPull !== null && this.high?.sessionId === sessionAtPull
              ? sessionAtPull
              : null;
        if (pulled.toast !== null) {
          this.applyPull(pulled.toast);
        } else if (retiring !== null) {
          const missedPush = this.wrongSessionPushDuringReconcile;
          this.isolateSession();
          this.render();
          this.notifyHeight();
          if (missedPush) {
            return this.reconcileSession(null);
          }
        }
        this.tryReportSurfaceEmpty();
        this.notifyHeight();
      },
      (error: unknown) => {
        if (token === this.reconcileToken) {
          this.reconcilePending = false;
        }
        this.onError("get_auto_fit_toast_state", error);
      },
    );
  }

  private isolateSession(): void {
    if (this.high !== null) {
      this.retiredSessions.add(this.high.sessionId);
    }
    this.sessionEpoch += 1;
    this.toast = null;
    this.high = null;
    this.retained.clear();
    this.surface.resetForSession();
    this.undoTarget = null;
    this.openTarget = null;
    this.sendFailure = null;
    this.timers.resetForSession();
    this.hover.isolate();
  }

  // ---- 用户意图 ----

  pointerEnter(): void {
    this.hover.enter();
    this.pumpHover();
  }

  pointerLeave(): void {
    this.hover.leave();
    this.pumpHover();
  }

  clickUndo(): void {
    const toast = this.toast;
    if (this.view().kind !== "shown" || toast === null || this.undoTarget !== null) {
      return;
    }
    if (toast.expiresAtMs === null || this.now() >= toast.expiresAtMs) {
      return;
    }
    const target: Target = { toastId: toast.toastId, toastSeq: toast.toastSeq };
    const sentRevision = toast.revision;
    const epoch = this.sessionEpoch;
    this.undoTarget = target;
    this.sendFailure = null;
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
          if (this.disposed || epoch !== this.sessionEpoch) {
            return;
          }
          this.undoTarget = null;
          if (response.result === "undone" && response.toast?.toastId === target.toastId) {
            this.timers.markUndone(target.toastId);
          }
          this.applyResponse(response.toast, target);
        },
        (error: unknown) => {
          if (this.disposed || epoch !== this.sessionEpoch) {
            return;
          }
          this.undoTarget = null;
          this.sendFailure = { toastId: target.toastId, revision: sentRevision, command: "undo" };
          this.onError("undo_auto_fit_toast", error);
          this.render();
        },
      );
  }

  clickOpenMain(): void {
    const toast = this.toast;
    if (this.view().kind !== "failed" || toast === null || this.openTarget !== null) {
      return;
    }
    const target: Target = { toastId: toast.toastId, toastSeq: toast.toastSeq };
    const sentRevision = toast.revision;
    const epoch = this.sessionEpoch;
    this.openTarget = target;
    this.sendFailure = null;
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
          if (this.disposed || epoch !== this.sessionEpoch) {
            return;
          }
          this.openTarget = null;
          this.applyResponse(response.toast, target);
        },
        (error: unknown) => {
          if (this.disposed || epoch !== this.sessionEpoch) {
            return;
          }
          this.openTarget = null;
          this.sendFailure = { toastId: target.toastId, revision: sentRevision, command: "open_main" };
          this.onError("open_main_for_undo", error);
          this.render();
        },
      );
  }

  // ---- 后端来的快照 ----

  applyPush(incoming: AutoFitToastSnapshot): void {
    if (this.retained.update(incoming)) {
      this.render();
      return;
    }
    const decision = this.decide(incoming);
    if (decision === "wrong-session" && this.reconcilePending) {
      this.wrongSessionPushDuringReconcile = true;
    }
    if (decision === "accept" || decision === "duplicate") {
      this.pushWake += 1;
      this.epochHasSnapshot = true;
    }
    if (decision === "accept") {
      this.synced = true;
      this.accept(incoming);
      if (this.pullPending) {
        this.pushAdvancedDuringSync = true;
      }
    }
    if ((decision === "accept" || decision === "duplicate") && this.surface.isSameRoundExpiryAfterReport(incoming)) {
      this.tryReportSurfaceEmpty();
    }
    this.notifyHeight();
  }

  applyPull(incoming: AutoFitToastSnapshot | null): void {
    const advanced = this.pullPending && this.pushAdvancedDuringSync;
    this.pullPending = false;
    this.pushAdvancedDuringSync = false;
    this.synced = true;
    if (incoming === null) {
      if (!advanced) {
        this.toast = null;
      }
      this.render();
      return;
    }
    this.retiredSessions.delete(incoming.sessionId);
    const decision = decideToast(this.high, null, incoming, true);
    if (decision === "accept" && this.high !== null && this.high.sessionId !== incoming.sessionId) {
      this.isolateSession();
    }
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
    if (this.decide(incoming) === "accept") {
      this.accept(incoming);
    } else {
      this.render();
    }
  }

  private accept(incoming: AutoFitToastSnapshot): void {
    const previous = this.toast;
    const newRound = previous === null || previous.toastId !== incoming.toastId;
    const view = this.view();
    const previousVisible = view.kind !== "hidden" && view.toastId === previous?.toastId;
    if (previous !== null && newRound) {
      this.retained.retire(previous, previousVisible, null);
      this.retained.evictFor(1);
    } else if (previous !== null && incoming.phase === "superseded" && previous.phase === "shown") {
      this.retained.retire(previous, previousVisible, incoming);
    }
    this.toast = incoming;
    this.high = highWaterOf(incoming);
    this.timers.clearHiddenByTimer();
    if (newRound) {
      // 新一轮取代旧轮：旧轮的“已撤销”收尾与悬停意图都作废，悬停状态也不继承（PR #180 审查 3）。
      this.timers.clearUndone();
      this.hover.reset();
    }
    this.timers.armExpiry(this.toast, () => this.toast);
    this.render();
    this.pumpHover();
  }

  private pumpHover(): void {
    this.hover.pump(() => ({
      toast: this.toast,
      viewKind: this.view().kind,
      epoch: this.sessionEpoch,
      isCurrentEpoch: (epoch) => epoch === this.sessionEpoch,
      isDisposed: () => this.disposed,
      applyResponse: (incoming, target) => this.applyResponse(incoming, target),
      onError: (operation, error) => this.onError(operation, error),
    }));
  }

  private render(): void {
    this.notifyHeight();
    const next = computeToastView({
      toast: this.toast,
      undone: this.timers.undone(),
      undoTarget: this.undoTarget,
      openTarget: this.openTarget,
      sendFailure: this.sendFailure,
      hiddenByTimerRevision: this.timers.hiddenByTimerRevision(),
      nowMs: this.now(),
    });
    if (next.kind === "hidden") {
      // 卡片已卸载，不会再收到离开事件：不能让残留的“在上面”影响之后的提示。
      this.hover.reset();
    }
    const retained = this.retained.views();
    const previous = this.presentation;
    const retainedChanged = !sameRetainedViews(retained, previous.retained);
    const viewChanged = !sameToastView(next, previous.view);
    if (!retainedChanged && !viewChanged && this.synced === previous.synced) {
      return;
    }
    this.presentation = {
      view: viewChanged ? next : previous.view,
      retained: retainedChanged ? retained : previous.retained,
      synced: this.synced,
    };
    for (const listener of [...this.listeners]) {
      listener(next);
    }
  }
}
