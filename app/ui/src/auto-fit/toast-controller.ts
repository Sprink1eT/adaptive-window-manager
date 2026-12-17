// 撤销提示控制器（#171）：把后端推送、拉取与命令响应收敛成提示窗要画的一种状态。
// 与框架无关，React 组件只订阅 view。规则来自 77 号契约 M3a 增补：
// - 判序与参考状态机共用 decideToast，只按 (sessionId, toastSeq, revision)；
// - 本地定时隐藏绑定 (toastId, revision, expiresAtMs)，旧定时器不误隐藏已延长的提示；
// - 命令响应 toast 为 null 时只清除它所针对的那一轮，不误擦更新的提示；
// - 只有用户点击才发 undo / open_main_for_undo；本控制器从不请求聚焦或激活窗口；
// - 叠放（ADR 0011 第 3 节）：被新一轮取代的旧提示在本地保留一份快照，只用于展示，
//   最多与当前一轮合计两条；对账、判序和撤销仍只针对最新一轮；
// - 提示面全部消失后由宿主调 reportSurfaceEmpty，带已观察水位请后端不激活地隐藏提示窗
//   （report_toast_surface_empty）；首次失败即停用，改靠后端超时兜底。
// - #214：悬停暂停倒计时（当前卡由后端算，旧卡用 toast-timeline 在本地算，不发命令）；
//   每张卡可点 × 关闭（当前卡与失败卡发 dismiss_auto_fit_toast，旧普通卡只本地移除），
//   关过的 toastId 不再出现；提示面有卡时至少每 10 秒续一次租约（renew_toast_surface_lease）。
import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import { decideToast, highWaterOf, type ToastHighWater } from "../ipc/m3a-auto-fit-ordering";
import type {
  AutoFitFailureCategory,
  AutoFitHoldAction,
  AutoFitToastHold,
  AutoFitToastSnapshot,
  DismissAutoFitToastResponse,
  FittedSize,
  ReportToastSurfaceEmptyRequest,
  ReportToastSurfaceEmptyResponse,
} from "../ipc/m3a-auto-fit-shapes";
import { TOAST_SURFACE_LEASE_INTERVAL_MAX_MS } from "../ipc/m3a-auto-fit-shapes";
import type { Unsubscribe } from "../ipc/client";
import { holdTimeline, releaseTimeline, type ToastTimeline } from "./toast-timeline";

/**
 * 画倒计时条所需的不随时间变化的数据（#214）：签发寿命、截止与本次暂停。
 * 只有快照带 lifetimeMs 时才有；视图按 toastCountdown 在渲染时算比例。
 */
export interface CountdownSource {
  lifetimeMs: number;
  expiresAtMs: number;
  hold: AutoFitToastHold | null;
}
import type { ToastHeightBaseline } from "./toast-height-reporter";

/** 提示窗此刻该画的内容。 */
export type ToastView =
  | { kind: "hidden" }
  | {
      kind: "shown";
      toastId: string;
      fittedSize: FittedSize | null;
      undoPending: boolean;
      sendFailed: boolean;
      countdown?: CountdownSource;
    }
  | { kind: "undone"; toastId: string; leaving: boolean }
  | {
      kind: "failed";
      toastId: string;
      category: AutoFitFailureCategory;
      openPending: boolean;
      sendFailed: boolean;
    };

/**
 * 叠放里保留的较早提示（ADR 0011 第 3 节），旧的在前。
 * superseded：已被新一轮取代，显示“已有新的适配”，无撤销按钮，跑完自己的截止时刻。
 * failed：撤销失败的保留态，不会被挤掉，仍可打开适窗，到主窗口重试或放弃后收起。
 */
export type RetainedView =
  | { kind: "superseded"; toastId: string; countdown?: CountdownSource }
  | {
      kind: "failed";
      toastId: string;
      category: AutoFitFailureCategory;
      openPending: boolean;
      sendFailed: boolean;
    };

/**
 * 提示窗是否“全部消失”：当前一轮已收起（含退场动画结束），且叠放里没有保留的旧提示。
 * 这是唯一的判定处；ToastHost 据此调 reportSurfaceEmpty，由后端复核水位后隐藏原生窗口，前端不自己隐藏。
 */
export function isToastSurfaceEmpty(current: ToastView, retained: readonly RetainedView[]): boolean {
  return current.kind === "hidden" && retained.length === 0;
}

/** 同时最多显示的提示条数（含当前一轮），ADR 0011 第 3 节。失败保留态不被挤掉，可能使条数超出。 */
export const MAX_STACKED_TOASTS = 2;

interface Retained {
  snapshot: AutoFitToastSnapshot;
  kind: "superseded" | "failed";
  cancelTimer: (() => void) | null;
  openPending: boolean;
  sendFailed: boolean;
  /** 旧普通卡的本地倒计时（#214），沿用被取代前最后一份 shown 快照的截止与暂停。 */
  timeline: ToastTimeline | null;
  lifetimeMs: number | undefined;
}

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

/** 空面报告去重用的水位。 */
interface SurfaceMark {
  sessionId: string;
  toastSeq: number;
  revision: number;
}

function sameMark(a: SurfaceMark | null, b: SurfaceMark | null): boolean {
  return (
    a !== null && b !== null && a.sessionId === b.sessionId && a.toastSeq === b.toastSeq && a.revision === b.revision
  );
}

function defaultTimer(callback: () => void, delayMs: number): () => void {
  const handle = setTimeout(callback, delayMs);
  return () => clearTimeout(handle);
}

/**
 * 订阅或首次拉取失败后的重试间隔（毫秒），共 4 次、约 15 秒内用完。
 * 第一次 1 秒：后端刚以不激活方式显示窗口、前端偶发失败时，用户几乎看不出延迟；
 * 之后翻倍，总时长 15 秒，长于一条普通提示的 10 秒寿命，提示到期后再重试没有意义。
 */
export const SYNC_RETRY_DELAYS_MS: readonly number[] = [1000, 2000, 4000, 8000];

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
  /**
   * 是否已拿到后端的权威结果（首次拉取成功，或接受过一条推送）。
   * 订阅或首次拉取失败时为 false：此时的“没有提示”只是不知道，不能据此让宿主隐藏窗口。
   */
  private synced = false;
  /** 叠放里保留的较早提示，旧的在前。 */
  private retained: Retained[] = [];
  private retainedCache: readonly RetainedView[] = [];
  private lastSynced = false;
  private syncRetries = 0;
  private cancelSyncRetry: (() => void) | null = null;
  private pushAdvancedDuringSync = false;
  /** 本地截止定时器已触发并隐藏的修订；新修订到来即失效。 */
  private hiddenByTimerRevision: number | null = null;
  private cancelExpiry: (() => void) | null = null;

  private undoTarget: Target | null = null;
  private openTarget: Target | null = null;
  private undone: { toastId: string; leaving: boolean; done: boolean } | null = null;
  private cancelUndone: (() => void) | null = null;

  /** 指针是否在卡片上。悬停意图由它与快照的 held 推出：在上且未保活 → hold；不在且已保活 → release。 */
  private pointerInside = false;
  /** 在途的悬停请求（同一时刻最多一条）。 */
  private hoverInFlight: AutoFitHoldAction | null = null;
  /** 悬停请求连续被判 stale 的次数；到 2 次停止补发，等下一次指针事件，防止异常情况下空转。 */
  private hoverStaleCount = 0;
  /** 用户点的命令没能发到后端（IPC 失败）：在对应那一版提示上给一句可再试的说明。 */
  private sendFailure: { toastId: string; revision: number; command: "undo" | "open_main" } | null = null;

  /** 空面隐藏通知是否可用：任一次调用失败即置 false，之后不再调用（契约“兼容与后端超时兜底”）。 */
  private surfaceReportAvailable = true;
  private surfaceReportInFlight = false;
  /** 上一次报告的水位；同一水位只报告一次，对账后水位前进且仍为空面才再报。 */
  private surfaceReportedMark: SurfaceMark | null = null;
  /** 已为其补报过空面的关闭卡（#214），每张最多一次。 */
  private rereportedForDismiss = new Set<string>();
  /** 空面报告在途时收到关闭生效：响应回来后（未隐藏）清掉去重水位再补报。 */
  private surfaceRearmAfterInFlight = false;
  /** 最近一次空面报告的结果是 still_active（只有此时关闭生效才需要补报）。 */
  private surfaceLastStillActive = false;
  /**
   * 宿主最近一次说的是“提示面已空”（退场动画结束）还是“有内容”。控制器自己的视图在退场动画开始时就变空，
   * 只凭它补报会在新一轮还在淡出时提前隐藏窗口；补报必须等宿主确认空面。
   */
  private hostSurfaceEmpty = false;
  /**
   * 会话代次：错会话对账后复位基线时加一。命令发出时记下代次，响应回来时代次已变就丢弃，
   * 旧会话迟到的响应不会在空基线上复活旧提示，也不会把同名 toastId 的新提示误判为已撤销。
   */
  private sessionEpoch = 0;
  /** 错会话对账拉取的序号，只认最近一次发出的那条。 */
  private reconcileToken = 0;
  /** 对账拉取在途期间是否丢过错会话推送：空拉取复位后要再可信拉取一次，免得丢掉新会话的首推。 */
  private reconcilePending = false;
  private wrongSessionPushDuringReconcile = false;

  /** 用户点 × 关过的 toastId（#214）：之后同一 toastId 的推送、拉取和迟到响应都不再显示。 */
  private closedIds = new Set<string>();
  /** 关闭命令可用；首次调用失败即停用，之后 × 只在本地移除。 */
  private dismissAvailable = true;
  /** 租约（#214）：可用标志与下一次续租的定时器。 */
  private leaseAvailable = true;
  private cancelLease: (() => void) | null = null;

  /** #244 本文档代次（来自受信拉取，旧后端为 null）与定向快照唤醒计数。 */
  private surfaceEpoch: string | null = null;
  /** 当前文档代次下是否有受信快照：拉回 null 且期间无推送时为假，此时不报高度（契约：无快照不报告）。 */
  private epochHasSnapshot = false;
  private pushWake = 0;
  /** 可信拉取确认已不存在的会话：之后迟到的该会话推送或响应一律当旧数据丢弃，可信拉取再拉回它才解除。 */
  private retiredSessionId: string | null = null;
  private readonly heightListeners = new Set<() => void>();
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

  /**
   * 先订阅再拉取：拉取期间推送已推进时，拉回的 null 不得擦掉推送结果。
   * 首次尝试结束即返回；订阅或拉取失败时按 SYNC_RETRY_DELAYS_MS 在后台有限重试（卸载即取消）。
   */
  async start(): Promise<void> {
    await this.syncOnce();
  }

  /** 一次同步尝试：缺监听就订阅（同一时刻最多一次），再拉取；失败则排下一次重试。 */
  private async syncOnce(): Promise<void> {
    if (this.disposed) {
      return;
    }
    if (this.unsubscribe === null) {
      let unsubscribe: () => void;
      try {
        unsubscribe = await this.client.onToastChanged((toast) => this.applyPush(toast));
      } catch (error) {
        // 订阅失败：不拉取，也不算同步（synced 保持 false），视图不会让宿主隐藏窗口。
        this.onError("subscribe_auto_fit_toast", error);
        this.scheduleSyncRetry();
        return;
      }
      if (this.disposed) {
        unsubscribe();
        return;
      }
      this.unsubscribe = unsubscribe;
    }
    if (this.synced) {
      // 重试等待期间已接受过推送：已有权威结果，不再拉取。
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
      this.scheduleSyncRetry();
    }
  }

  private scheduleSyncRetry(): void {
    if (this.disposed || this.synced) {
      return;
    }
    const delay = SYNC_RETRY_DELAYS_MS[this.syncRetries];
    if (delay === undefined) {
      // 重试用尽：不伪造空结果、不报告隐藏，窗口保持后端给的状态；
      // 已订阅时之后的推送仍会让视图同步。兜底由原生端负责（#170）。
      this.onError("sync_retry_exhausted", null);
      return;
    }
    this.syncRetries += 1;
    this.cancelSyncRetry = this.setTimer(() => {
      this.cancelSyncRetry = null;
      void this.syncOnce();
    }, delay);
  }

  dispose(): void {
    this.disposed = true;
    this.cancelSyncRetry?.();
    this.cancelSyncRetry = null;
    for (const entry of this.retained) {
      entry.cancelTimer?.();
    }
    this.retained = [];
    this.unsubscribe?.();
    this.unsubscribe = null;
    this.cancelExpiry?.();
    this.cancelUndone?.();
    this.cancelLease?.();
    this.cancelLease = null;
    this.listeners.clear();
    this.heightListeners.clear();
  }

  // ---- #244 高度报告基线 ----

  /** 发高度所需的受信基线；旧后端（无文档代次）或还没见过任何提示时为 null。 */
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

  /** 基线可能变化时通知（拉取、推送、渲染）；由高度报告方自行去重。 */
  onHeightBaseline(listener: () => void): () => void {
    this.heightListeners.add(listener);
    return () => this.heightListeners.delete(listener);
  }

  /**
   * 高度报告回 stale_state 后的一次受信重新拉取，走与空面报告相同的会话对账：
   * 只认最后发起的那次拉取；拉回快照按可信拉取接纳；拉回 null 且水位没前进，说明旧会话已不存在，
   * 文档代次与会话一起切换——退役旧会话的水位、显示与之后迟到的推送，基线置空不报，
   * 等新会话的第一条推送（拉取在途时丢过的错会话推送会再拉一次接回）。期间已接受过的更新不被迟到的 null 擦掉。
   */
  repullForHeight(): Promise<void> {
    const high = this.high;
    return this.reconcileSession(
      high === null ? null : { sessionId: high.sessionId, toastSeq: high.toastSeq, revision: high.revision },
    );
  }

  /** 判序：已退役会话的推送与命令响应当旧数据丢弃。 */
  private decide(incoming: AutoFitToastSnapshot): ReturnType<typeof decideToast> {
    if (incoming.sessionId === this.retiredSessionId) {
      return "stale";
    }
    return decideToast(this.high, null, incoming, false);
  }

  /** 受信拉取带回文档代次；有快照，或拉取期间已接受过推送，才算这一代次下有快照。 */
  private adoptEpoch(surfaceEpoch: string | undefined, hasSnapshot: boolean, wakeAtPull: number): void {
    this.surfaceEpoch = surfaceEpoch ?? null;
    this.epochHasSnapshot = hasSnapshot || this.pushWake !== wakeAtPull;
  }

  private notifyHeight(): void {
    for (const listener of [...this.heightListeners]) {
      listener();
    }
  }

  /** 叠放里保留的较早提示（旧的在前），引用在内容变化时才换，可直接作外部存储快照。 */
  retainedViews(): readonly RetainedView[] {
    return this.retainedCache;
  }

  /** 在保留的失败提示上点“打开适窗”：与当前一轮的同名命令相同，只是目标是那一轮。 */
  clickOpenMainRetained(toastId: string): void {
    const entry = this.retained.find((item) => item.kind === "failed" && item.snapshot.toastId === toastId);
    if (entry === undefined || entry.openPending) {
      return;
    }
    const snapshot = entry.snapshot;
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
            this.updateRetained(response.toast);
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

  /** 见 synced：只有为 true 时，视图的“不可见”才可以让宿主隐藏窗口。 */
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
    return this.lastView;
  }

  /** 只读的内部基线与在途意图，供共享场景测试逐步对拍；不参与渲染。 */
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
      pendingHoverAction: this.hoverInFlight,
    };
  }

  /** 空面隐藏通知的当前状态（测试与诊断用）。 */
  surfaceReportState(): { available: boolean; inFlight: boolean } {
    return { available: this.surfaceReportAvailable, inFlight: this.surfaceReportInFlight };
  }

  /**
   * 提示面已全部消失（宿主在退场动画结束后调用）：带已观察的最高水位报告后端，
   * 由后端复核水位后以不激活方式隐藏提示窗。前端自己不隐藏窗口。
   * - 未同步、仍有内容、没见过任何提示（无会话可报）、已停用或已有一条在途时不发；
   *   在途期间宿主再说空面，只记下来，响应回来后若水位已前进再补报一次；
   * - 失败（未知命令、not_implemented、未授权、响应形状不合或传输错误）即停用，不重试；
   * - still_active / stale_state 不隐藏，按回带快照对账；stale_state 且无快照（会话不合）时可信拉取一次。
   */
  reportSurfaceEmpty(): void {
    this.hostSurfaceEmpty = true;
    this.tryReportSurfaceEmpty();
  }

  /** 宿主的提示面又有内容了（新提示出现）：在它退场结束前不得补报空面。 */
  surfaceVisible(): void {
    this.hostSurfaceEmpty = false;
  }

  private tryReportSurfaceEmpty(): void {
    if (
      this.disposed ||
      !this.surfaceReportAvailable ||
      this.surfaceReportInFlight ||
      !this.synced ||
      !this.hostSurfaceEmpty
    ) {
      return;
    }
    if (!isToastSurfaceEmpty(this.lastView, this.retainedCache)) {
      return;
    }
    const high = this.high;
    if (high === null) {
      // 本会话只见过 toast: null：拉取的 null 不带会话标识，无从报告；提示窗也从未因提示显示过。
      return;
    }
    const mark: SurfaceMark = { sessionId: high.sessionId, toastSeq: high.toastSeq, revision: high.revision };
    if (sameMark(mark, this.surfaceReportedMark)) {
      return;
    }
    const sent = { sessionId: high.sessionId, lastToastSeq: high.toastSeq, lastRevision: high.revision };
    const epoch = this.sessionEpoch;
    this.surfaceReportedMark = mark;
    this.surfaceReportInFlight = true;
    this.client.reportToastSurfaceEmpty(sent).then(
      (response) => {
        if (this.disposed || epoch !== this.sessionEpoch) {
          return;
        }
        this.surfaceReportInFlight = false;
        const rearm = this.surfaceRearmAfterInFlight;
        this.surfaceRearmAfterInFlight = false;
        this.surfaceLastStillActive = response.result === "still_active";
        if (rearm && this.surfaceLastStillActive) {
          this.surfaceReportedMark = null;
        }
        this.applySurfaceResponse(response, sent);
      },
      (error: unknown) => {
        if (epoch === this.sessionEpoch) {
          this.surfaceReportInFlight = false;
        }
        this.surfaceReportAvailable = false;
        this.onError("report_toast_surface_empty", error);
      },
    );
  }

  private applySurfaceResponse(response: ReportToastSurfaceEmptyResponse, sent: ReportToastSurfaceEmptyRequest): void {
    const incoming = response.toast;
    if (incoming !== null) {
      this.noteDismissLanded(incoming);
    }
    if (incoming === null) {
      if (response.result === "stale_state") {
        void this.reconcileSession({ sessionId: sent.sessionId, toastSeq: sent.lastToastSeq, revision: sent.lastRevision });
        return;
      }
    } else if (this.updateRetained(incoming)) {
      this.render();
    } else if (this.decide(incoming) === "accept") {
      this.accept(incoming);
    }
    if (
      response.result === "hidden" &&
      incoming !== null &&
      incoming.sessionId === sent.sessionId &&
      incoming.toastSeq === sent.lastToastSeq
    ) {
      // 后端已在这一轮隐藏：它顺带把到期的 shown 推进为 expired（修订 +1）不算新水位，不为此再报。
      this.surfaceReportedMark = {
        sessionId: incoming.sessionId,
        toastSeq: incoming.toastSeq,
        revision: incoming.revision,
      };
    }
    // 在途期间水位前进（新一轮已显示并退场完毕、迟到 hold、后端推进为终态）且宿主仍是空面：按新水位补报一次。
    this.tryReportSurfaceEmpty();
  }

  /**
   * 会话不合（stale_state + null）：只认可信拉取。拉回快照按可信拉取接纳（可切会话，切换时隔离旧会话）；
   * 拉回 null 时，若基线自报告发出后没有前进，说明旧会话已不存在，复位基线等新会话的第一条推送；
   * 期间已接受过更新的提示，迟到的 null 不擦它。
   * 拉取在途时丢过错会话推送（契约不许推送切会话）、拉回又是 null：复位后再可信拉取一次接回那一条；
   * 这次补充拉取（sentMark 为 null）不再派生拉取，最多两次，不会循环。
   * 跨代：拉回的文档代次与发起时不同且为 null，说明发起时那个会话在新代次下已不存在；
   * 即使期间接受过它的推送（水位前进），也一并退役，旧推送不能为新代次授权。
   */
  private reconcileSession(sentMark: SurfaceMark | null): Promise<void> {
    const epoch = this.sessionEpoch;
    this.reconcileToken += 1;
    const token = this.reconcileToken;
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
          this.retiredSessionId = retiring;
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

  /**
   * 丢掉旧会话的基线、保留卡及其定时器、去重水位与在途状态；旧会话迟到的响应凭代次丢弃。
   * 不渲染：换会话时紧接着接纳新快照，中间不出现一帧空面（不会因此误报空面）。
   */
  private isolateSession(): void {
    this.sessionEpoch += 1;
    this.toast = null;
    this.high = null;
    for (const entry of this.retained) {
      entry.cancelTimer?.();
    }
    this.retained = [];
    this.surfaceReportedMark = null;
    this.surfaceReportInFlight = false;
    this.rereportedForDismiss.clear();
    this.surfaceRearmAfterInFlight = false;
    this.surfaceLastStillActive = false;
    this.undoTarget = null;
    this.openTarget = null;
    this.hoverInFlight = null;
    this.sendFailure = null;
    this.hiddenByTimerRevision = null;
    this.cancelExpiry?.();
    this.cancelExpiry = null;
    this.closedIds = new Set();
    this.clearUndone();
    this.resetHover();
  }

  // ---- 用户意图 ----

  /** 鼠标进入：请求暂停倒计时（一次最多 30 秒，重复进入不续期，#214）。 */
  pointerEnter(): void {
    this.pointerInside = true;
    this.hoverStaleCount = 0;
    this.pumpHover();
  }

  /** 鼠标离开：请求释放（暂停未满 30 秒时从冻结的剩余接着倒数，#214）。 */
  pointerLeave(): void {
    this.pointerInside = false;
    this.hoverStaleCount = 0;
    this.pumpHover();
  }

  /** 指针进入叠放里的旧普通卡（#214）：只改本地时间线，不发命令。 */
  pointerEnterRetained(toastId: string): void {
    this.stepRetained(toastId, holdTimeline);
  }

  /** 指针离开叠放里的旧普通卡（#214）。 */
  pointerLeaveRetained(toastId: string): void {
    this.stepRetained(toastId, releaseTimeline);
  }

  private stepRetained(
    toastId: string,
    step: (timeline: ToastTimeline, nowMs: number) => ReturnType<typeof holdTimeline>,
  ): void {
    const entry = this.retained.find((item) => item.kind === "superseded" && item.snapshot.toastId === toastId);
    if (entry === undefined || entry.timeline === null) {
      return;
    }
    const next = step(entry.timeline, this.now());
    if (next.kind === "already_held" || next.kind === "already_released") {
      return;
    }
    entry.timeline = next.timeline;
    this.armRetainedTimer(entry);
    this.render();
  }

  /** 当前卡上点 ×（#214）：立即本地移除；普通卡与失败卡都发关闭命令，“已撤销”不响应。 */
  dismissCurrent(): void {
    const toast = this.toast;
    const kind = this.lastView.kind;
    if (toast === null || (kind !== "shown" && kind !== "failed")) {
      return;
    }
    // 这张卡仍在撤销时，先等结果，避免关闭标记遮住随后出现的失败卡。
    if (kind === "shown" && this.undoTarget?.toastId === toast.toastId) {
      return;
    }
    this.closedIds.add(toast.toastId);
    this.resetHover();
    this.render();
    this.sendDismiss(toast, 1);
  }

  /** 叠放里的旧卡上点 ×（#214）：失败卡发关闭命令，旧普通卡只本地移除。 */
  dismissRetained(toastId: string): void {
    const entry = this.retained.find((item) => item.snapshot.toastId === toastId);
    if (entry === undefined) {
      return;
    }
    entry.cancelTimer?.();
    this.retained = this.retained.filter((item) => item !== entry);
    this.closedIds.add(toastId);
    this.render();
    if (entry.kind === "failed") {
      this.sendDismiss(entry.snapshot, 1);
    }
  }

  /** 发关闭命令；stale_state 且同一卡仍未关闭时按新修订补发一次，最多两次。 */
  private sendDismiss(snapshot: AutoFitToastSnapshot, attempt: number): void {
    const dismiss = this.client.dismissToast;
    if (dismiss === undefined || !this.dismissAvailable) {
      return;
    }
    const target = { toastId: snapshot.toastId, toastSeq: snapshot.toastSeq };
    const epoch = this.sessionEpoch;
    dismiss
      .call(this.client, {
        sessionId: snapshot.sessionId,
        toastId: snapshot.toastId,
        undoToken: snapshot.undoToken,
        expectedRevision: snapshot.revision,
      })
      .then(
        (response: DismissAutoFitToastResponse) => {
          if (this.disposed || epoch !== this.sessionEpoch) {
            return;
          }
          const incoming = response.toast;
          if (incoming !== null) {
            this.noteDismissLanded(incoming);
          }
          if (incoming !== null && incoming.toastId === target.toastId) {
            if (decideToast(this.high, null, incoming, false) === "accept") {
              this.accept(incoming);
            }
            const retry =
              response.result === "stale_state" &&
              attempt < 2 &&
              incoming.sessionId === snapshot.sessionId &&
              incoming.revision > snapshot.revision &&
              incoming.dismissed !== true &&
              (incoming.phase === "shown" || incoming.phase === "undo_failed");
            if (retry) {
              this.sendDismiss(incoming, attempt + 1);
            }
          }
          this.render();
        },
        (error: unknown) => {
          if (this.disposed || epoch !== this.sessionEpoch) {
            return;
          }
          this.dismissAvailable = false;
          this.onError("dismiss_auto_fit_toast", error);
        },
      );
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
            this.markUndone(target.toastId);
          }
          this.applyResponse(response.toast, target);
        },
        (error: unknown) => {
          if (this.disposed || epoch !== this.sessionEpoch) {
            return;
          }
          this.undoTarget = null;
          // 命令没发到后端：提示没被消费，在这一版提示上说明可以再点一次。
          this.sendFailure = { toastId: target.toastId, revision: sentRevision, command: "undo" };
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
    this.noteDismissLanded(incoming);
    if (this.updateRetained(incoming)) {
      this.render();
      return;
    }
    const decision = this.decide(incoming);
    if (decision === "wrong-session" && this.reconcilePending) {
      this.wrongSessionPushDuringReconcile = true;
    }
    if (decision === "accept" || decision === "duplicate") {
      // 定向快照（含显示完成后与拉取同水位的那一条）只唤醒一次高度重测，不影响业务判序。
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
    if ((decision === "accept" || decision === "duplicate") && this.isSameRoundExpiryAfterReport(incoming)) {
      // 同轮到期推进：后端对旧修订回过 still_active 后不会自己再隐藏，提示面仍空时按新修订补报一次。
      // 迟到的 hold/undo 响应可能先把基线推进到这一修订，推送因而判为重复，也要补报；
      // 命令响应本身不触发。仍有旧卡、退场中、已停用或同一水位报过时由 tryReportSurfaceEmpty 挡下。
      this.tryReportSurfaceEmpty();
    }
    this.notifyHeight();
  }

  /**
   * 前端关过的卡在后端生效（#214）：最近一次空面报告若因该卡当时未关闭而得到 still_active（或仍在途），
   * 之后不会有人再报。每张卡最多一次：清掉去重水位（在途时等响应回来再清）并按最新水位补报。
   * 新卡已出现时提示面不空，tryReportSurfaceEmpty 不发；后端仍按水位与当时状态复核。
   */
  private noteDismissLanded(incoming: AutoFitToastSnapshot): void {
    if (
      incoming.dismissed !== true ||
      !this.closedIds.has(incoming.toastId) ||
      this.rereportedForDismiss.has(incoming.toastId) ||
      this.surfaceReportedMark === null ||
      (!this.surfaceReportInFlight && !this.surfaceLastStillActive) ||
      this.surfaceReportedMark.sessionId !== incoming.sessionId
    ) {
      return;
    }
    this.rereportedForDismiss.add(incoming.toastId);
    if (this.surfaceReportInFlight) {
      this.surfaceRearmAfterInFlight = true;
      return;
    }
    this.surfaceReportedMark = null;
    queueMicrotask(() => this.tryReportSurfaceEmpty());
  }

  /** incoming 是已报告过的那一轮的 expired，且修订高于已报的修订。 */
  private isSameRoundExpiryAfterReport(incoming: AutoFitToastSnapshot): boolean {
    const reported = this.surfaceReportedMark;
    return (
      incoming.phase === "expired" &&
      reported !== null &&
      reported.sessionId === incoming.sessionId &&
      reported.toastSeq === incoming.toastSeq &&
      incoming.revision > reported.revision
    );
  }

  applyPull(incoming: AutoFitToastSnapshot | null): void {
    const advanced = this.pullPending && this.pushAdvancedDuringSync;
    this.pullPending = false;
    this.pushAdvancedDuringSync = false;
    this.synced = true;
    if (incoming !== null) {
      this.noteDismissLanded(incoming);
    }
    if (incoming === null) {
      if (!advanced) {
        this.toast = null;
      }
      this.render();
      return;
    }
    if (incoming.sessionId === this.retiredSessionId) {
      // 可信拉取又拉回了它：会话仍在，解除退役。
      this.retiredSessionId = null;
    }
    const decision = decideToast(this.high, null, incoming, true);
    if (decision === "accept" && this.high !== null && this.high.sessionId !== incoming.sessionId) {
      // 可信拉取换会话：旧会话的在途请求、保留卡、定时器与去重水位一并作废，新会话同号 toastId 不受牵连。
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
    const previousVisible =
      previous !== null &&
      this.lastView.kind !== "hidden" &&
      "toastId" in this.lastView &&
      this.lastView.toastId === previous.toastId;
    if (previous !== null && newRound) {
      this.retire(previous, previousVisible, null);
      this.evictFor(1);
    } else if (previous !== null && incoming.phase === "superseded" && previous.phase === "shown") {
      // 同一轮被推进为 superseded（新一轮的推送还没到）：先转成保留的旧提示，跑完原截止时刻。
      this.retire(previous, previousVisible, incoming);
    }
    this.toast = incoming;
    this.high = highWaterOf(incoming);
    this.hiddenByTimerRevision = null;
    if (newRound) {
      // 新一轮取代旧轮：旧轮的“已撤销”收尾与悬停意图都作废，悬停状态也不继承。
      // 旧卡片卸载时浏览器不发离开事件，继承会让新提示被错误暂停（PR #180 审查 3）；
      // 指针真在新卡片上时，下一次移动会触发进入事件，再正常保活。
      this.clearUndone();
      this.resetHover();
    }
    this.armExpiry();
    this.render();
    this.pumpHover();
  }

  // ---- 叠放 ----

  /**
   * 把被取代的一轮转成保留的旧提示。失败保留态一律保留；正在显示的普通提示保留到它自己的截止时刻；
   * 已到期、已撤销收尾或本来就没显示的不保留。
   */
  private retire(old: AutoFitToastSnapshot, wasVisible: boolean, terminal: AutoFitToastSnapshot | null): void {
    if (this.retained.some((entry) => entry.snapshot.toastId === old.toastId) || this.closedIds.has(old.toastId)) {
      return;
    }
    if (old.phase === "undo_failed" && old.failureCategory !== undefined) {
      if (old.dismissed === true) {
        return;
      }
      this.retained.push({
        snapshot: old,
        kind: "failed",
        cancelTimer: null,
        openPending: false,
        sendFailed: false,
        timeline: null,
        lifetimeMs: undefined,
      });
      return;
    }
    const deadline = old.expiresAtMs;
    if (!wasVisible || old.phase !== "shown" || deadline === null || this.now() >= deadline) {
      return;
    }
    const entry: Retained = {
      snapshot: terminal ?? old,
      kind: "superseded",
      cancelTimer: null,
      openPending: false,
      sendFailed: false,
      // 截止与暂停取被取代前看到的那一版（#214）：仍在暂停的继续暂停，不重置起点和 30 秒上限。
      timeline: { expiresAtMs: deadline, hold: old.hold ?? null },
      lifetimeMs: old.lifetimeMs,
    };
    this.armRetainedTimer(entry);
    this.retained.push(entry);
  }

  /** 旧普通卡到本地截止时移出叠放；截止随本地暂停变化，每次重排。 */
  private armRetainedTimer(entry: Retained): void {
    entry.cancelTimer?.();
    const timeline = entry.timeline;
    if (timeline === null) {
      entry.cancelTimer = null;
      return;
    }
    entry.cancelTimer = this.setTimer(
      () => {
        entry.cancelTimer = null;
        if (entry.timeline !== timeline) {
          return;
        }
        this.retained = this.retained.filter((item) => item !== entry);
        this.render();
      },
      Math.max(0, timeline.expiresAtMs - this.now()),
    );
  }

  /** 给即将显示的 incoming 条腾位：超出上限时移出最旧的非失败提示；全是失败保留态时不移。 */
  private evictFor(incoming: number): void {
    while (this.retained.length + incoming > MAX_STACKED_TOASTS) {
      const index = this.retained.findIndex((entry) => entry.kind === "superseded");
      if (index < 0) {
        return;
      }
      this.retained[index].cancelTimer?.();
      this.retained.splice(index, 1);
    }
  }

  /**
   * 属于某条保留提示的快照（推送或开主窗响应）只更新那一条，不进入当前一轮的判序：
   * 失败提示按修订前进刷新类别，转 closed（主窗重试成功或放弃）或其他相位即收起；
   * 已取代的旧提示不再随后端变化。返回 true 表示已处理。
   */
  private updateRetained(incoming: AutoFitToastSnapshot): boolean {
    const entry = this.retained.find((item) => item.snapshot.toastId === incoming.toastId);
    if (entry === undefined) {
      return false;
    }
    if (entry.kind === "superseded" || incoming.sessionId !== entry.snapshot.sessionId) {
      return true;
    }
    if (incoming.revision <= entry.snapshot.revision) {
      return true;
    }
    if (incoming.phase === "undo_failed" && incoming.failureCategory !== undefined && incoming.dismissed !== true) {
      entry.snapshot = incoming;
      entry.sendFailed = false;
    } else {
      this.retained = this.retained.filter((item) => item !== entry);
    }
    return true;
  }

  private computeRetained(): readonly RetainedView[] {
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
    this.hoverStaleCount = 0;
  }

  private clearUndone(): void {
    this.cancelUndone?.();
    this.cancelUndone = null;
    this.undone = null;
  }

  // ---- 悬停：同一时刻只有一条在途，响应回来后按最新意图补发 ----

  private pumpHover(): void {
    const toast = this.toast;
    if (
      this.hoverInFlight !== null ||
      toast === null ||
      toast.phase !== "shown" ||
      this.lastView.kind !== "shown" ||
      this.hoverStaleCount >= 2
    ) {
      return;
    }
    // 意图由指针位置与快照推出，而不是记住“上一次想做什么”：
    // 迟到的 held 响应若让已离开（或卡片已收起）的提示重新显示，这里会立即补一次 release，
    // 不会让它在没人看的情况下被保活到 60 秒（PR #180 审查补充）。
    let action: AutoFitHoldAction;
    if (this.pointerInside && !toast.held) {
      action = "hold";
    } else if (!this.pointerInside && toast.held) {
      action = "release";
    } else {
      return;
    }
    const target = { toastId: toast.toastId, toastSeq: toast.toastSeq };
    const epoch = this.sessionEpoch;
    this.hoverInFlight = action;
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
          if (epoch !== this.sessionEpoch) {
            return;
          }
          this.hoverInFlight = null;
          if (this.disposed) {
            return;
          }
          this.hoverStaleCount = response.result === "stale_state" ? this.hoverStaleCount + 1 : 0;
          this.applyResponse(response.toast, target);
          this.pumpHover();
        },
        (error: unknown) => {
          if (epoch !== this.sessionEpoch) {
            return;
          }
          this.hoverInFlight = null;
          // 停止补发，等下一次指针事件再试；不打扰用户。
          this.hoverStaleCount = 2;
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

  private render(): void {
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

  // ---- 提示面租约（#214） ----

  /** 提示面有卡且已同步、见过提示时保持续租定时器；变空就停。 */
  private armLease(): void {
    const needed =
      this.leaseAvailable &&
      this.client.renewToastSurfaceLease !== undefined &&
      this.synced &&
      this.high !== null &&
      !isToastSurfaceEmpty(this.lastView, this.retainedCache);
    if (!needed) {
      this.cancelLease?.();
      this.cancelLease = null;
      return;
    }
    if (this.cancelLease === null) {
      this.cancelLease = this.setTimer(() => this.renewLease(), TOAST_SURFACE_LEASE_INTERVAL_MAX_MS);
    }
  }

  private renewLease(): void {
    this.cancelLease = null;
    const renew = this.client.renewToastSurfaceLease;
    const high = this.high;
    if (this.disposed || renew === undefined || high === null || !this.leaseAvailable) {
      return;
    }
    renew
      .call(this.client, { sessionId: high.sessionId, lastToastSeq: high.toastSeq, lastRevision: high.revision })
      .then(
        () => undefined,
        (error: unknown) => {
          // 首次失败即停用、不重试：旧卡可能被原生兜底提前收走，属于可接受的降级。
          this.leaseAvailable = false;
          this.cancelLease?.();
          this.cancelLease = null;
          if (!this.disposed) {
            this.onError("renew_toast_surface_lease", error);
          }
        },
      );
    this.armLease();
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
