// M3a 模拟后端（#171）：后端 #170 接线前，前端按同一契约开发与演示用。
// 按契约的检查顺序与提示相位机模拟最小后端：签发、悬停保活、绑定撤销、
// 失败保留态、主窗重试/放弃收尾、取代与过期。默认数据与共享样例
// m3a-auto-fit-v1.json 的 commands 段一致（测试逐值对拍），时钟与定时器可注入。
// 这里的窗口标识与原因码是虚构值，只出现在 main 的 UndoState 里，提示快照不带。
import type { MainUndoActions } from "../auto-fit/undo-actions";
import type { Unsubscribe } from "./client";
import type { AutoFitMainClient, AutoFitToastClient } from "./m3a-auto-fit-client";
import { holdTimeline, releaseTimeline } from "../auto-fit/toast-timeline";
import { MockSurfaceHeight } from "./m3a-toast-height-mock";
import {
  TOAST_SURFACE_LEASE_GRACE_MS,
  type AutoFitFailureCategory,
  type AutoFitSnapshot,
  type AutoFitToastSnapshot,
  type DismissAutoFitToastRequest,
  type DismissAutoFitToastResponse,
  type FittedSize,
  type GetAutoFitStateResponse,
  type OpenMainForUndoRequest,
  type OpenMainForUndoResponse,
  type RenewToastSurfaceLeaseRequest,
  type RenewToastSurfaceLeaseResponse,
  type ReportToastSurfaceEmptyRequest,
  type ReportToastSurfaceEmptyResponse,
  type SetAutoFitToastHoldRequest,
  type SetAutoFitToastHoldResponse,
  type UndoAutoFitToastRequest,
  type UndoAutoFitToastResponse,
} from "./m3a-auto-fit-shapes";
import type {
  AbandonUndoResponse,
  IpcError,
  RetryUndoResponse,
  UndoState,
  UndoStateChangedEvent,
} from "./types";
import { CONTRACT_VERSION } from "./types";

/** 撤销（及主窗重试）的模拟结果：成功，或四类失败之一。 */
export type MockUndoOutcome = "success" | AutoFitFailureCategory;

export interface MockAutoFitBackendOptions {
  /** 后端时钟（Unix 毫秒）。默认 Date.now。 */
  nowMs?: () => number;
  /** 定时器。传 null 关闭自动过期（测试里手动调用 tick）。 */
  schedule?: ((callback: () => void, delayMs: number) => () => void) | null;
  /** 常规提示寿命（毫秒），后端策略值，不上线缆。默认 10000，与样例一致。 */
  toastLifetimeMs?: number;
  /** 初始开关快照，默认取样例 get_auto_fit_state 响应。 */
  initialState?: AutoFitSnapshot;
  /** 初始提示，默认取样例 get_auto_fit_toast_state 响应；null 表示本会话未签发过。 */
  initialToast?: AutoFitToastSnapshot | null;
}

const SESSION_ID = "session-1";
const SAMPLE_ISSUED_AT_MS = 1760000001000;
const SAMPLE_LIFETIME_MS = 10000;

/** 样例默认开关快照：开启、未暂停。 */
export function sampleAutoFitState(): AutoFitSnapshot {
  return {
    contractVersion: CONTRACT_VERSION,
    sessionId: SESSION_ID,
    switchEnabled: true,
    paused: false,
    effectiveEnabled: true,
    stateVersion: 2,
    changedAtMs: SAMPLE_ISSUED_AT_MS,
  };
}

/** 样例默认提示：toast-1 首次签发，适配到 820 × 640。 */
export function sampleToast(): AutoFitToastSnapshot {
  return {
    contractVersion: CONTRACT_VERSION,
    sessionId: SESSION_ID,
    toastId: "toast-1",
    toastSeq: 1,
    undoToken: "undo-token-toast-1",
    revision: 1,
    phase: "shown",
    held: false,
    issuedAtMs: SAMPLE_ISSUED_AT_MS,
    expiresAtMs: SAMPLE_ISSUED_AT_MS + SAMPLE_LIFETIME_MS,
    affectedCount: 1,
    changedAtMs: SAMPLE_ISSUED_AT_MS,
    fittedSize: { width: 820, height: 640 },
  };
}

/** 模拟失败时 main 的 UndoState 里放的虚构原因码（只给主窗，提示窗看不到）。 */
const MOCK_REASON_CODES: Record<AutoFitFailureCategory, string> = {
  window_closed: "window_gone",
  blocked_by_system: "elevated_window",
  moved_by_user: "moved_by_user",
  unknown: "state_mismatch",
};

function clone<T>(value: T): T {
  return structuredClone(value);
}

function idleUndoState(): UndoState {
  return {
    canUndo: false,
    phase: "idle",
    historyDepth: 0,
    activeItemCount: 0,
    failedCount: 0,
    lastFailure: null,
  };
}

type BoundRequest = UndoAutoFitToastRequest;

/** 续租判定的输入（#214，后端义务的参考写法，样例 lease_cases 锁定）。 */
export interface LeaseState {
  sessionId: string;
  /** 最新一轮的水位 [toastSeq, revision]；本会话未签发过为 null。 */
  latest: [number, number] | null;
  /** 原生兜底截止；未布防（最新一轮仍需要提示面）为 null。 */
  fallbackDeadlineMs: number | null;
}

/** 续租：会话或水位不合回 stale_state；兜底已布防时截止推到 max(原截止, now + 15000)。 */
export function decideLease(
  state: LeaseState,
  request: RenewToastSurfaceLeaseRequest,
  nowMs: number,
): { result: RenewToastSurfaceLeaseResponse["result"]; fallbackDeadlineMs: number | null } {
  const latest = state.latest;
  if (
    request.sessionId !== state.sessionId ||
    latest === null ||
    request.lastToastSeq !== latest[0] ||
    request.lastRevision !== latest[1]
  ) {
    return { result: "stale_state", fallbackDeadlineMs: state.fallbackDeadlineMs };
  }
  if (state.fallbackDeadlineMs === null) {
    return { result: "not_needed", fallbackDeadlineMs: null };
  }
  return {
    result: "renewed",
    fallbackDeadlineMs: Math.max(state.fallbackDeadlineMs, nowMs + TOAST_SURFACE_LEASE_GRACE_MS),
  };
}

/** 最新一轮仍需要提示面：shown，或未被关闭的 undo_failed。 */
function needsSurface(toast: AutoFitToastSnapshot): boolean {
  return toast.phase === "shown" || (toast.phase === "undo_failed" && toast.dismissed !== true);
}

/** 绑定请求核对的结果：要么得到当前活跃（修订相符）的提示，要么给出终止结果。 */
type BoundCheck =
  | { kind: "active"; toast: AutoFitToastSnapshot }
  | { kind: "stale"; toast: AutoFitToastSnapshot | null }
  | { kind: "terminal"; toast: AutoFitToastSnapshot };

export class MockAutoFitBackend {
  private readonly now: () => number;
  private readonly schedule: ((callback: () => void, delayMs: number) => () => void) | null;
  private readonly lifetimeMs: number;
  private state: AutoFitSnapshot;
  private latest: AutoFitToastSnapshot | null;
  /** 墓碑表：本会话每一轮提示按 toastId 索引的最新快照。 */
  private readonly tombstones = new Map<string, AutoFitToastSnapshot>();
  private toastSeq: number;
  private nextOutcome: MockUndoOutcome = "success";
  private busy = false;
  private unavailable = false;
  /** 模拟旧后端：未注册 report_toast_surface_empty。 */
  private surfaceEmptySupported = true;
  /** 提示面经空面复核隐藏的次数，含占用解除后的确认。 */
  surfaceHiddenCount = 0;
  private pendingEmpty: ReportToastSurfaceEmptyRequest | null = null;
  /** 模拟旧后端：未注册 dismiss_auto_fit_toast / renew_toast_surface_lease（#214）。 */
  private dismissSupported = true;
  private leaseSupported = true;
  /** 续租回 renewed 的次数（#214）。 */
  leaseRenewedCount = 0;
  /** 模拟的原生兜底截止（#214）：最新一轮不再需要提示面时布防，按旧规则 65 秒。 */
  fallbackDeadlineMs: number | null = null;
  /** #244 高度报告；默认是旧后端（拉取不带文档代次），调 surfaceHeight.enable 模拟新后端。 */
  readonly surfaceHeight = new MockSurfaceHeight();
  private undoState: UndoState = idleUndoState();
  private cancelExpiry: (() => void) | null = null;
  private readonly toastHandlers = new Set<(toast: AutoFitToastSnapshot) => void>();
  private readonly stateHandlers = new Set<(state: AutoFitSnapshot) => void>();
  private readonly undoHandlers = new Set<(event: UndoStateChangedEvent) => void>();
  private readonly openMainHandlers = new Set<() => void>();

  constructor(options: MockAutoFitBackendOptions = {}) {
    this.now = options.nowMs ?? (() => Date.now());
    this.schedule =
      options.schedule === undefined
        ? (callback, delayMs) => {
            const handle = setTimeout(callback, delayMs);
            return () => clearTimeout(handle);
          }
        : options.schedule;
    this.lifetimeMs = options.toastLifetimeMs ?? SAMPLE_LIFETIME_MS;
    this.state = clone(options.initialState ?? sampleAutoFitState());
    const initialToast = options.initialToast === undefined ? sampleToast() : options.initialToast;
    this.latest = initialToast === null ? null : clone(initialToast);
    this.toastSeq = initialToast?.toastSeq ?? 0;
    if (this.latest !== null) {
      this.tombstones.set(this.latest.toastId, this.latest);
      this.armExpiry();
    }
  }

  /** 提示窗视角的客户端（只含提示的 4 条命令与提示事件）。 */
  toastClient(): AutoFitToastClient {
    return {
      getToastState: () =>
        this.reply(() => {
          const epoch = this.surfaceHeight.epoch;
          return epoch === null ? { toast: this.latestCopy() } : { toast: this.latestCopy(), surfaceEpoch: epoch };
        }),
      undoToast: (request) => this.reply(() => this.undo(request)),
      setToastHold: (request) => this.reply(() => this.hold(request)),
      openMainForUndo: (request) => this.reply(() => this.openMain(request)),
      reportToastSurfaceEmpty: (request) =>
        this.surfaceEmptySupported
          ? this.reply(() => this.reportSurfaceEmpty(request))
          : Promise.reject(this.surfaceEmptyUnsupportedError()),
      reportToastSurfaceHeight: (request) => this.reply(() => this.surfaceHeight.respond(request, this.latest)),
      onToastChanged: (handler) => this.listen(this.toastHandlers, handler),
      dismissToast: (request) =>
        this.dismissSupported
          ? this.reply(() => this.dismiss(request))
          : Promise.reject(this.unsupportedError("dismiss_auto_fit_toast")),
      renewToastSurfaceLease: (request) =>
        this.leaseSupported
          ? this.reply(() => this.renewLease(request))
          : Promise.reject(this.unsupportedError("renew_toast_surface_lease")),
    };
  }

  /** 主窗视角的开关只读客户端。 */
  mainClient(): AutoFitMainClient {
    return {
      getAutoFitState: (): Promise<GetAutoFitStateResponse> =>
        this.unavailable
          ? Promise.reject(this.unavailableError())
          : this.reply(() => ({ autoFitState: clone(this.state) })),
      onAutoFitStateChanged: (handler) => this.listen(this.stateHandlers, handler),
    };
  }

  /** 主窗撤销处用的 v1 撤销命令子集，与提示失败态联动。 */
  undoActions(): MainUndoActions {
    return {
      getUndoState: () => this.reply(() => clone(this.undoState)),
      retryUndo: () => this.reply(() => this.retryFromMain()),
      abandonUndo: () => this.reply(() => this.abandonFromMain()),
      onUndoStateChanged: (handler) => this.listen(this.undoHandlers, handler),
    };
  }

  /** 演示：主窗被 open_main_for_undo 打开时通知（真实环境由原生端聚焦主窗）。 */
  onOpenMain(handler: () => void): Unsubscribe {
    this.openMainHandlers.add(handler);
    return () => {
      this.openMainHandlers.delete(handler);
    };
  }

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

  private undo(request: UndoAutoFitToastRequest): UndoAutoFitToastResponse {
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

  private hold(request: SetAutoFitToastHoldRequest): SetAutoFitToastHoldResponse {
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
  private dismiss(request: DismissAutoFitToastRequest): DismissAutoFitToastResponse {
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
  private renewLease(request: RenewToastSurfaceLeaseRequest): RenewToastSurfaceLeaseResponse {
    const latest = this.latest;
    const decision = decideLease(
      {
        sessionId: this.state.sessionId,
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
  private reportSurfaceEmpty(request: ReportToastSurfaceEmptyRequest): ReportToastSurfaceEmptyResponse {
    if (request.sessionId !== this.state.sessionId) {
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

  private hasUndismissedFailure(): boolean {
    for (const toast of this.tombstones.values()) {
      if (toast.phase === "undo_failed" && toast.dismissed !== true) {
        return true;
      }
    }
    return false;
  }

  private recheckPendingEmpty(): void {
    if (this.pendingEmpty === null || this.hasUndismissedFailure()) {
      return;
    }
    const request = this.pendingEmpty;
    this.pendingEmpty = null;
    this.reportSurfaceEmpty(request);
  }

  private openMain(request: OpenMainForUndoRequest): OpenMainForUndoResponse {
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

  private retryFromMain(): RetryUndoResponse {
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

  private abandonFromMain(): AbandonUndoResponse {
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

  private findBound(request: BoundRequest): AutoFitToastSnapshot | null {
    if (request.sessionId !== this.state.sessionId) {
      return null;
    }
    return this.tombstones.get(request.toastId) ?? null;
  }

  /** 契约检查顺序 ③~⑦：会话、墓碑、令牌、终态精确反馈、活跃态修订。 */
  private checkBound(request: BoundRequest): BoundCheck {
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

  private terminalUndoResult(toast: AutoFitToastSnapshot): UndoAutoFitToastResponse["result"] {
    if (toast.phase === "expired" || toast.phase === "superseded") {
      return toast.phase;
    }
    return "already_consumed";
  }

  private terminalHoldResult(toast: AutoFitToastSnapshot): SetAutoFitToastHoldResponse["result"] {
    if (toast.phase === "expired" || toast.phase === "superseded") {
      return toast.phase;
    }
    return "already_consumed";
  }

  private expireIfDue(toast: AutoFitToastSnapshot): boolean {
    if (toast.expiresAtMs !== null && this.now() >= toast.expiresAtMs) {
      this.advance(toast, { phase: "expired", held: false });
      return true;
    }
    return false;
  }

  private failToast(toast: AutoFitToastSnapshot, category: AutoFitFailureCategory): void {
    delete toast.lifetimeMs;
    if (toast.dismissed !== true) {
      this.pendingEmpty = null;
    }
    this.advance(toast, { phase: "undo_failed", held: false, expiresAtMs: null, failureCategory: category });
    this.setUndoState({
      canUndo: false,
      phase: "retry_required",
      historyDepth: 1,
      activeItemCount: 0,
      failedCount: 1,
      lastFailure: { windowId: "win-mock-0001", reasonCode: MOCK_REASON_CODES[category] },
    });
  }

  private closeFailedToast(toast: AutoFitToastSnapshot): void {
    const now = this.now();
    const expiresAtMs = Math.max(now, toast.issuedAtMs + 1);
    delete toast.failureCategory;
    this.advance(toast, { phase: "closed", held: false, expiresAtMs });
    this.recheckPendingEmpty();
  }

  /** 有效变化：修订 +1、打戳并发事件。 */
  private advance(toast: AutoFitToastSnapshot, patch: Partial<AutoFitToastSnapshot>): void {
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
  private armFallback(): void {
    const toast = this.latest;
    if (toast === null || needsSurface(toast) || this.hasUndismissedFailure()) {
      this.fallbackDeadlineMs = null;
    } else if (this.fallbackDeadlineMs === null) {
      this.fallbackDeadlineMs = Math.max(this.now(), toast.issuedAtMs + 65000);
    }
  }

  private armExpiry(): void {
    this.cancelExpiry?.();
    this.cancelExpiry = null;
    const toast = this.latest;
    if (this.schedule === null || toast === null || toast.phase !== "shown" || toast.expiresAtMs === null) {
      return;
    }
    this.cancelExpiry = this.schedule(() => this.tick(), Math.max(0, toast.expiresAtMs - this.now()));
  }

  private updateState(patch: Partial<Pick<AutoFitSnapshot, "switchEnabled" | "paused">>): void {
    const next = { ...this.state, ...patch };
    next.effectiveEnabled = next.switchEnabled && !next.paused;
    next.stateVersion = this.state.stateVersion + 1;
    next.changedAtMs = this.now();
    this.state = next;
    for (const handler of [...this.stateHandlers]) {
      handler(clone(next));
    }
  }

  private setUndoState(undoState: UndoState): void {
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

  private latestCopy(): AutoFitToastSnapshot | null {
    return this.latest === null ? null : clone(this.latest);
  }

  private emitToast(toast: AutoFitToastSnapshot): void {
    for (const handler of [...this.toastHandlers]) {
      handler(clone(toast));
    }
  }

  private listen<T>(handlers: Set<(value: T) => void>, handler: (value: T) => void): Promise<Unsubscribe> {
    handlers.add(handler);
    return Promise.resolve(() => {
      handlers.delete(handler);
    });
  }

  /** 命令统一走异步，模拟真实 invoke 的“响应晚于点击”。 */
  private reply<T>(produce: () => T): Promise<T> {
    return Promise.resolve().then(produce);
  }

  private unavailableError(): IpcError {
    return { code: "not_implemented", message: "后端未提供自动适配状态", command: "get_auto_fit_state" };
  }

  private surfaceEmptyUnsupportedError(): IpcError {
    return { code: "not_implemented", message: "该命令尚未接入真实实现", command: "report_toast_surface_empty" };
  }

  private unsupportedError(command: string): IpcError {
    return { code: "not_implemented", message: "该命令尚未接入真实实现", command };
  }

  private notRetryError(): IpcError {
    return { code: "invalid_argument", message: "当前没有待重试的撤销", field: "undoState.phase", reason: "not_retry_required" };
  }
}
