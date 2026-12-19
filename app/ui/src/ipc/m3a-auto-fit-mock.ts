import { MockAutoFitBackendBase, clone, idleUndoState, MOCK_REASON_CODES, needsSurface, type BoundRequest, type BoundCheck, type MockUndoOutcome } from "./m3a-auto-fit-mock-base";
export * from "./m3a-auto-fit-mock-base";
import { decideLease } from "./m3a-auto-fit-mock-data";
import { holdTimeline, releaseTimeline } from "../auto-fit/toast-timeline";
import { CONTRACT_VERSION, type IpcError, type UndoState, type RetryUndoResponse, type AbandonUndoResponse, type UndoStateChangedEvent } from "./types";
import type { Unsubscribe } from "./client";
import type { AutoFitSnapshot, AutoFitToastSnapshot, FittedSize, UndoAutoFitToastRequest, UndoAutoFitToastResponse, SetAutoFitToastHoldRequest, SetAutoFitToastHoldResponse, DismissAutoFitToastRequest, DismissAutoFitToastResponse, RenewToastSurfaceLeaseRequest, RenewToastSurfaceLeaseResponse, ReportToastSurfaceEmptyRequest, ReportToastSurfaceEmptyResponse, OpenMainForUndoRequest, OpenMainForUndoResponse, AutoFitFailureCategory } from "./m3a-auto-fit-shapes";

export class MockAutoFitBackend extends MockAutoFitBackendBase {
  // ---- 演示与测试的控制面：模拟“后端里发生了什么”。 ----

  /**
   * 模拟一次新窗口适配成功：开关关闭或暂停时不签发（返回 null）。
   * 签发新一轮会把仍可撤销的上一轮推进为 superseded。
   */
  fitNewWindow(fittedSize?: FittedSize): AutoFitToastSnapshot | null {
    if (!this.state.effectiveEnabled) {
      return null;
    }
    const now = this.now();
    if (this.latest !== null && this.latest.phase === "shown") {
      this.advance(this.latest, { phase: "superseded", held: false });
    }
    this.toastSeq += 1;
    const toast: AutoFitToastSnapshot = {
      contractVersion: CONTRACT_VERSION,
      sessionId: this.state.sessionId,
      toastId: `toast-${this.toastSeq}`,
      toastSeq: this.toastSeq,
      undoToken: `undo-token-toast-${this.toastSeq}`,
      revision: 1,
      phase: "shown",
      held: false,
      issuedAtMs: now,
      expiresAtMs: now + this.lifetimeMs,
      lifetimeMs: this.lifetimeMs,
      affectedCount: 1,
      changedAtMs: now,
    };
    if (fittedSize !== undefined) {
      toast.fittedSize = { ...fittedSize };
    }
    this.pendingEmpty = null;
    this.latest = toast;
    this.tombstones.set(toast.toastId, toast);
    this.emitToast(toast);
    this.armExpiry();
    this.armFallback();
    return clone(toast);
  }

  /** 模拟没有注册关闭与续租命令的旧后端（#214）。 */
  setDismissAndLeaseSupported(supported: boolean): void {
    this.dismissSupported = supported;
    this.leaseSupported = supported;
  }

  /** 模拟没有注册空面隐藏通知的旧后端。 */
  setSurfaceEmptySupported(supported: boolean): void {
    this.surfaceEmptySupported = supported;
  }

  /** 下一次撤销（提示或主窗重试）的结果。 */
  setNextUndoOutcome(outcome: MockUndoOutcome): void {
    this.nextOutcome = outcome;
  }

  /** 托盘开关（真实环境只在原生托盘切换）。 */
  setSwitchEnabled(enabled: boolean): void {
    this.updateState({ switchEnabled: enabled });
  }

  /** 托盘“暂停 1 小时”。 */
  setPaused(paused: boolean): void {
    this.updateState({ paused });
  }

  /** 模拟后端忙（有未完成操作）：撤销回 busy、不消费提示。 */
  setBusy(busy: boolean): void {
    this.busy = busy;
  }

  /** 模拟主窗读不到开关状态（旧后端或命令未注册）。 */
  setUnavailable(unavailable: boolean): void {
    this.unavailable = unavailable;
  }

  /** 推进后端时钟检查：到期的 shown 提示推进为 expired。 */
  tick(): void {
    const toast = this.latest;
    if (toast !== null && toast.phase === "shown" && toast.expiresAtMs !== null && this.now() >= toast.expiresAtMs) {
      this.advance(toast, { phase: "expired", held: false });
    }
  }

  // ---- 命令实现 ----

  protected undo(request: UndoAutoFitToastRequest): UndoAutoFitToastResponse {
    const check = this.checkBound(request);
    if (check.kind === "stale") {
      return { result: "stale_state", toast: check.toast };
    }
    if (check.kind === "terminal") {
      return { result: this.terminalUndoResult(check.toast), toast: check.toast };
    }
    const toast = check.toast;
    if (this.expireIfDue(toast)) {
      return { result: "expired", toast: clone(toast) };
    }
    if (this.busy) {
      return { result: "busy", toast: clone(toast) };
    }
    this.advance(toast, { phase: "consumed", held: false });
    const outcome = this.nextOutcome;
    if (outcome === "success") {
      return { result: "undone", toast: clone(toast) };
    }
    this.failToast(toast, outcome);
    return { result: "undo_failed_retry_required", toast: clone(toast) };
  }

  protected hold(request: SetAutoFitToastHoldRequest): SetAutoFitToastHoldResponse {
    const check = this.checkBound(request);
    if (check.kind === "stale") {
      return { result: "stale_state", toast: check.toast };
    }
    if (check.kind === "terminal") {
      return { result: this.terminalHoldResult(check.toast), toast: check.toast };
    }
    const toast = check.toast;
    if (this.expireIfDue(toast)) {
      return { result: "expired", toast: clone(toast) };
    }
    const timeline = { expiresAtMs: toast.expiresAtMs ?? this.now(), hold: toast.hold ?? null };
    const step =
      request.action === "hold" ? holdTimeline(timeline, this.now()) : releaseTimeline(timeline, this.now());
    if (step.kind === "already_held" || step.kind === "already_released") {
      return { result: step.kind, toast: clone(toast) };
    }
    if (step.kind === "expired") {
      this.advance(toast, { phase: "expired", held: false });
      return { result: "expired", toast: clone(toast) };
    }
    const next = step.timeline;
    this.advance(toast, { held: next.hold !== null, expiresAtMs: next.expiresAtMs, ...(next.hold ? { hold: next.hold } : {}) });
    return { result: step.kind, toast: clone(toast) };
  }

  /** 关闭一张卡（#214）：契约检查顺序 ③~⑨。 */
  protected dismiss(request: DismissAutoFitToastRequest): DismissAutoFitToastResponse {
    const toast = this.findBound(request);
    if (toast === null) {
      return { result: "stale_state", toast: null };
    }
    if (request.undoToken !== toast.undoToken) {
      return { result: "stale_state", toast: clone(toast) };
    }
    if (toast.dismissed === true || (toast.phase !== "shown" && toast.phase !== "undo_failed")) {
      if (request.expectedRevision > toast.revision) {
        return { result: "stale_state", toast: clone(toast) };
      }
      return { result: toast.dismissed === true ? "already_dismissed" : "already_ended", toast: clone(toast) };
    }
    if (request.expectedRevision !== toast.revision) {
      return { result: "stale_state", toast: clone(toast) };
    }
    if (toast.phase === "shown") {
      const expiresAtMs = Math.max(this.now(), toast.issuedAtMs + 1);
      this.advance(toast, { phase: "expired", held: false, expiresAtMs, dismissed: true });
    } else {
      this.advance(toast, { dismissed: true });
      this.recheckPendingEmpty();
    }
    return { result: "dismissed", toast: clone(toast) };
  }

  /** 续租（#214）：核对会话与最新水位，兜底已布防时推迟截止。 */
  protected renewLease(request: RenewToastSurfaceLeaseRequest): RenewToastSurfaceLeaseResponse {
    const latest = this.latest;
    const decision = decideLease(
      {
        sessionId: this.state.sessionId,
        surfaceEpoch: this.surfaceHeight.epoch ?? "11111111111111111111111111111111",
        latest: latest === null ? null : [latest.toastSeq, latest.revision],
        fallbackDeadlineMs: this.fallbackDeadlineMs,
      },
      request,
      this.now(),
    );
    this.fallbackDeadlineMs = decision.fallbackDeadlineMs;
    if (decision.result === "renewed") {
      this.leaseRenewedCount += 1;
    }
    return { result: decision.result };
  }

  /**
   * 契约检查顺序 ③~⑥（①鉴权、②形状由真实后端负责）：会话、水位精确对比、shown 到期推进、相位判定。
   */
  protected reportSurfaceEmpty(request: ReportToastSurfaceEmptyRequest): ReportToastSurfaceEmptyResponse {
    if (request.surfaceEpoch !== (this.surfaceHeight.epoch ?? "11111111111111111111111111111111") || request.sessionId !== this.state.sessionId) {
      return { result: "stale_state", toast: null };
    }
    const toast = this.latest;
    if (toast === null) {
      if (request.lastToastSeq !== 0 || request.lastRevision !== 0) {
        return { result: "stale_state", toast: null };
      }
      this.surfaceHiddenCount += 1;
      return { result: "hidden", toast: null };
    }
    if (request.lastToastSeq !== toast.toastSeq || request.lastRevision !== toast.revision) {
      return { result: "stale_state", toast: clone(toast) };
    }
    if (toast.phase === "shown" && toast.expiresAtMs !== null && this.now() >= toast.expiresAtMs) {
      this.advance(toast, { phase: "expired", held: false });
    }
    if (needsSurface(toast)) {
      return { result: "still_active", toast: clone(toast) };
    }
    if (this.hasUndismissedFailure()) {
      this.pendingEmpty = { ...request, lastRevision: toast.revision };
      return { result: "stale_state", toast: clone(toast) };
    }
    this.surfaceHiddenCount += 1;
    return { result: "hidden", toast: clone(toast) };
  }

  protected hasUndismissedFailure(): boolean {
    for (const toast of this.tombstones.values()) {
      if (toast.phase === "undo_failed" && toast.dismissed !== true) {
        return true;
      }
    }
    return false;
  }

  protected recheckPendingEmpty(): void {
    if (this.pendingEmpty === null || this.hasUndismissedFailure()) {
      return;
    }
    const request = this.pendingEmpty;
    this.pendingEmpty = null;
    this.reportSurfaceEmpty(request);
  }

  protected openMain(request: OpenMainForUndoRequest): OpenMainForUndoResponse {
    const known = this.findBound(request);
    if (known === null) {
      return { result: "stale_state", toast: null };
    }
    const toast = known;
    if (request.undoToken !== toast.undoToken || request.expectedRevision > toast.revision) {
      return { result: "stale_state", toast: clone(toast) };
    }
    if (toast.phase === "expired" || toast.phase === "superseded") {
      return { result: toast.phase, toast: clone(toast) };
    }
    if (toast.phase === "undo_failed") {
      if (request.expectedRevision !== toast.revision) {
        return { result: "stale_state", toast: clone(toast) };
      }
      for (const handler of [...this.openMainHandlers]) {
        handler();
      }
      return { result: "opened", toast: clone(toast) };
    }
    return { result: "not_failed", toast: clone(toast) };
  }

  protected retryFromMain(): RetryUndoResponse {
    const toast = this.latest;
    if (this.undoState.phase !== "retry_required" || toast === null || toast.phase !== "undo_failed") {
      throw this.notRetryError();
    }
    // 契约：retry_undo 回“新一轮恢复开始后的状态”（restoring），终态随后经推送到达。
    // 收尾排在本次响应之前的微任务里，刻意复现“终态推送先于响应”的乱序（PR #180 审查 2）。
    const outcome = this.nextOutcome;
    this.setUndoState({
      ...this.undoState,
      phase: "restoring",
      activeItemCount: this.undoState.failedCount,
      failedCount: 0,
      lastFailure: null,
    });
    const response = { undoState: clone(this.undoState) };
    queueMicrotask(() => {
      if (outcome === "success") {
        this.closeFailedToast(toast);
        this.setUndoState(idleUndoState());
      } else {
        this.failToast(toast, outcome);
      }
    });
    return response;
  }

  protected abandonFromMain(): AbandonUndoResponse {
    const toast = this.latest;
    if (this.undoState.phase !== "retry_required" || toast === null || toast.phase !== "undo_failed") {
      throw this.notRetryError();
    }
    const abandonedWindowIds = this.undoState.lastFailure ? [this.undoState.lastFailure.windowId] : [];
    this.closeFailedToast(toast);
    this.setUndoState(idleUndoState());
    return { undoState: clone(this.undoState), abandonedWindowIds };
  }

  // ---- 相位机辅助 ----

  protected findBound(request: BoundRequest): AutoFitToastSnapshot | null {
    if (request.sessionId !== this.state.sessionId) {
      return null;
    }
    return this.tombstones.get(request.toastId) ?? null;
  }

  /** 契约检查顺序 ③~⑦：会话、墓碑、令牌、终态精确反馈、活跃态修订。 */
  protected checkBound(request: BoundRequest): BoundCheck {
    const toast = this.findBound(request);
    if (toast === null) {
      return { kind: "stale", toast: null };
    }
    if (request.undoToken !== toast.undoToken) {
      return { kind: "stale", toast: clone(toast) };
    }
    if (toast.phase !== "shown") {
      return request.expectedRevision <= toast.revision
        ? { kind: "terminal", toast: clone(toast) }
        : { kind: "stale", toast: clone(toast) };
    }
    if (request.expectedRevision !== toast.revision) {
      return { kind: "stale", toast: clone(toast) };
    }
    return { kind: "active", toast };
  }

  protected terminalUndoResult(toast: AutoFitToastSnapshot): UndoAutoFitToastResponse["result"] {
    if (toast.phase === "expired" || toast.phase === "superseded") {
      return toast.phase;
    }
    return "already_consumed";
  }

  protected terminalHoldResult(toast: AutoFitToastSnapshot): SetAutoFitToastHoldResponse["result"] {
    if (toast.phase === "expired" || toast.phase === "superseded") {
      return toast.phase;
    }
    return "already_consumed";
  }

  protected expireIfDue(toast: AutoFitToastSnapshot): boolean {
    if (toast.expiresAtMs !== null && this.now() >= toast.expiresAtMs) {
      this.advance(toast, { phase: "expired", held: false });
      return true;
    }
    return false;
  }

  protected failToast(toast: AutoFitToastSnapshot, category: AutoFitFailureCategory): void {
    delete toast.lifetimeMs;
    if (toast.dismissed !== true) {
      this.pendingEmpty = null;
    }
    this.advance(toast, { phase: "undo_failed", held: false, expiresAtMs: null, failureCategory: category });
    if (toast.dismissed !== true) {
      this.fallbackDeadlineMs = Math.max(this.fallbackDeadlineMs ?? 0, this.now() + 65000);
    }
    this.setUndoState({
      canUndo: false,
      phase: "retry_required",
      historyDepth: 1,
      activeItemCount: 0,
      failedCount: 1,
      lastFailure: { windowId: "win-mock-0001", reasonCode: MOCK_REASON_CODES[category] },
    });
  }

  protected closeFailedToast(toast: AutoFitToastSnapshot): void {
    const now = this.now();
    const expiresAtMs = Math.max(now, toast.issuedAtMs + 1);
    delete toast.failureCategory;
    this.advance(toast, { phase: "closed", held: false, expiresAtMs });
    this.recheckPendingEmpty();
  }

  /** 有效变化：修订 +1、打戳并发事件。 */
  protected advance(toast: AutoFitToastSnapshot, patch: Partial<AutoFitToastSnapshot>): void {
    Object.assign(toast, patch);
    if (!toast.held) {
      delete toast.hold;
    }
    toast.revision += 1;
    toast.changedAtMs = this.now();
    this.emitToast(toast);
    if (toast === this.latest) {
      this.armExpiry();
    }
    this.armFallback();
  }

  /** 没有卡占用提示面时布防 65 秒兜底。真实后端在原生端计时。 */
  protected armFallback(): void {
    const toast = this.latest;
    if (toast === null || (needsSurface(toast) && !this.hasUndismissedFailure())) {
      this.fallbackDeadlineMs = null;
    } else if (this.fallbackDeadlineMs === null) {
      this.fallbackDeadlineMs = Math.max(this.now(), toast.issuedAtMs + 65000);
    }
  }

  protected armExpiry(): void {
    this.cancelExpiry?.();
    this.cancelExpiry = null;
    const toast = this.latest;
    if (this.schedule === null || toast === null || toast.phase !== "shown" || toast.expiresAtMs === null) {
      return;
    }
    this.cancelExpiry = this.schedule(() => this.tick(), Math.max(0, toast.expiresAtMs - this.now()));
  }

  protected updateState(patch: Partial<Pick<AutoFitSnapshot, "switchEnabled" | "paused">>): void {
    const next = { ...this.state, ...patch };
    next.effectiveEnabled = next.switchEnabled && !next.paused;
    next.stateVersion = this.state.stateVersion + 1;
    next.changedAtMs = this.now();
    this.state = next;
    for (const handler of [...this.stateHandlers]) {
      handler(clone(next));
    }
  }

  protected setUndoState(undoState: UndoState): void {
    this.undoState = undoState;
    const event: UndoStateChangedEvent = {
      contractVersion: CONTRACT_VERSION,
      undoState: clone(undoState),
      changedAtMs: this.now(),
    };
    for (const handler of [...this.undoHandlers]) {
      handler(clone(event));
    }
  }

  protected latestCopy(): AutoFitToastSnapshot | null {
    return this.latest === null ? null : clone(this.latest);
  }

  protected emitToast(toast: AutoFitToastSnapshot): void {
    for (const handler of [...this.toastHandlers]) {
      handler(clone(toast));
    }
  }

  protected listen<T>(handlers: Set<(value: T) => void>, handler: (value: T) => void): Promise<Unsubscribe> {
    handlers.add(handler);
    return Promise.resolve(() => {
      handlers.delete(handler);
    });
  }

  /** 命令统一走异步，模拟真实 invoke 的“响应晚于点击”。 */
  protected reply<T>(produce: () => T): Promise<T> {
    return Promise.resolve().then(produce);
  }

  protected unavailableError(): IpcError {
    return { code: "not_implemented", message: "后端未提供自动适配状态", command: "get_auto_fit_state" };
  }

  protected surfaceEmptyUnsupportedError(): IpcError {
    return { code: "not_implemented", message: "该命令尚未接入真实实现", command: "report_toast_surface_empty" };
  }

  protected unsupportedError(command: string): IpcError {
    return { code: "not_implemented", message: "该命令尚未接入真实实现", command };
  }

  protected notRetryError(): IpcError {
    return { code: "invalid_argument", message: "当前没有待重试的撤销", field: "undoState.phase", reason: "not_retry_required" };
  }
}
