// M3a 模拟后端（#171）：后端 #170 接线前，前端按同一契约开发与演示用。
// 按契约的检查顺序与提示相位机模拟最小后端：签发、悬停保活、绑定撤销、
// 失败保留态、主窗重试/放弃收尾、取代与过期。默认数据与共享样例
// m3a-auto-fit-v1.json 的 commands 段一致（测试逐值对拍），时钟与定时器可注入。
// 这里的窗口标识与原因码是虚构值，只出现在 main 的 UndoState 里，提示快照不带。
import { SAMPLE_LIFETIME_MS, sampleAutoFitState, sampleToast } from "./m3a-auto-fit-mock-data";
export { sampleAutoFitState, sampleToast, decideLease } from "./m3a-auto-fit-mock-data";
export type { LeaseState } from "./m3a-auto-fit-mock-data";
import type { MainUndoActions } from "../auto-fit/undo-actions";
import type { Unsubscribe } from "./client";
import type { AutoFitMainClient, AutoFitToastClient } from "./m3a-auto-fit-client";
import { MockSurfaceHeight } from "./m3a-toast-height-mock";
import {
  type AutoFitFailureCategory,
  type AutoFitSnapshot,
  type AutoFitToastSnapshot,
  type DismissAutoFitToastRequest,
  type DismissAutoFitToastResponse,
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
  legacySurfaceEpoch?: boolean;
}

/** 模拟失败时 main 的 UndoState 里放的虚构原因码（只给主窗，提示窗看不到）。 */
export const MOCK_REASON_CODES: Record<AutoFitFailureCategory, string> = {
  window_closed: "window_gone",
  blocked_by_system: "elevated_window",
  moved_by_user: "moved_by_user",
  unknown: "state_mismatch",
};

export function clone<T>(value: T): T {
  return structuredClone(value);
}

export function idleUndoState(): UndoState {
  return {
    canUndo: false,
    phase: "idle",
    historyDepth: 0,
    activeItemCount: 0,
    failedCount: 0,
    lastFailure: null,
  };
}

export type BoundRequest = UndoAutoFitToastRequest;

/** 最新一轮仍需要提示面：shown，或未被关闭的 undo_failed。 */
export function needsSurface(toast: AutoFitToastSnapshot): boolean {
  return toast.phase === "shown" || (toast.phase === "undo_failed" && toast.dismissed !== true);
}

/** 绑定请求核对的结果：要么得到当前活跃（修订相符）的提示，要么给出终止结果。 */
export type BoundCheck =
  | { kind: "active"; toast: AutoFitToastSnapshot }
  | { kind: "stale"; toast: AutoFitToastSnapshot | null }
  | { kind: "terminal"; toast: AutoFitToastSnapshot };

export abstract class MockAutoFitBackendBase {
  protected readonly now: () => number;
  protected readonly schedule: ((callback: () => void, delayMs: number) => () => void) | null;
  protected readonly lifetimeMs: number;
  protected readonly legacySurfaceEpoch: boolean;
  protected state: AutoFitSnapshot;
  protected latest: AutoFitToastSnapshot | null;
  /** 墓碑表：本会话每一轮提示按 toastId 索引的最新快照。 */
  protected readonly tombstones = new Map<string, AutoFitToastSnapshot>();
  protected toastSeq: number;
  protected nextOutcome: MockUndoOutcome = "success";
  protected busy = false;
  protected unavailable = false;
  /** 模拟旧后端：未注册 report_toast_surface_empty。 */
  protected surfaceEmptySupported = true;
  /** 提示面经空面复核隐藏的次数，含占用解除后的确认。 */
  surfaceHiddenCount = 0;
  protected pendingEmpty: ReportToastSurfaceEmptyRequest | null = null;
  /** 模拟旧后端：未注册 dismiss_auto_fit_toast / renew_toast_surface_lease（#214）。 */
  protected dismissSupported = true;
  protected leaseSupported = true;
  /** 续租回 renewed 的次数（#214）。 */
  leaseRenewedCount = 0;
  /** 模拟的原生兜底截止（#214）：最新一轮不再需要提示面时布防，按旧规则 65 秒。 */
  fallbackDeadlineMs: number | null = null;
  /** #244 高度报告；默认是旧后端（拉取不带文档代次），调 surfaceHeight.enable 模拟新后端。 */
  readonly surfaceHeight = new MockSurfaceHeight();
  protected undoState: UndoState = idleUndoState();
  protected cancelExpiry: (() => void) | null = null;
  protected readonly toastHandlers = new Set<(toast: AutoFitToastSnapshot) => void>();
  protected readonly stateHandlers = new Set<(state: AutoFitSnapshot) => void>();
  protected readonly undoHandlers = new Set<(event: UndoStateChangedEvent) => void>();
  protected readonly openMainHandlers = new Set<() => void>();

  constructor(options: MockAutoFitBackendOptions = {}) {
    this.legacySurfaceEpoch = options.legacySurfaceEpoch ?? false;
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
    const clientEpoch = this.surfaceHeight.epoch ?? (this.legacySurfaceEpoch ? null : "11111111111111111111111111111111");
    return {
      getToastState: () =>
        this.reply(() => {
          const activeEpoch = this.surfaceHeight.epoch ?? (this.legacySurfaceEpoch ? null : "11111111111111111111111111111111");
          const epoch = clientEpoch === activeEpoch ? clientEpoch : null;
          const retainedFailures = [...this.tombstones.values()].filter((toast) => toast.phase === "undo_failed" && toast.dismissed !== true).sort((a,b) => a.toastSeq - b.toastSeq).map(clone);
          return epoch === null ? { toast: this.latestCopy() } : { toast: this.latestCopy(), surfaceEpoch: epoch, retainedFailures };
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

  protected abstract undo(request: UndoAutoFitToastRequest): UndoAutoFitToastResponse;
  protected abstract hold(request: SetAutoFitToastHoldRequest): SetAutoFitToastHoldResponse;
  protected abstract dismiss(request: DismissAutoFitToastRequest): DismissAutoFitToastResponse;
  protected abstract renewLease(request: RenewToastSurfaceLeaseRequest): RenewToastSurfaceLeaseResponse;
  protected abstract reportSurfaceEmpty(request: ReportToastSurfaceEmptyRequest): ReportToastSurfaceEmptyResponse;
  protected abstract openMain(request: OpenMainForUndoRequest): OpenMainForUndoResponse;
  protected abstract retryFromMain(): RetryUndoResponse;
  protected abstract abandonFromMain(): AbandonUndoResponse;
  protected abstract armExpiry(): void;
  protected abstract latestCopy(): AutoFitToastSnapshot | null;
  protected abstract listen<T>(handlers: Set<(value: T) => void>, handler: (value: T) => void): Promise<Unsubscribe>;
  protected abstract reply<T>(produce: () => T): Promise<T>;
  protected abstract unavailableError(): IpcError;
  protected abstract surfaceEmptyUnsupportedError(): IpcError;
  protected abstract unsupportedError(command: string): IpcError;
}
