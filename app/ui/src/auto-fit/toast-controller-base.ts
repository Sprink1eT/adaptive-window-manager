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
import { decideToast, type ToastHighWater } from "../ipc/m3a-auto-fit-ordering";
import type {
  AutoFitHoldAction,
  AutoFitToastSnapshot,
  ReportToastSurfaceEmptyRequest,
  ReportToastSurfaceEmptyResponse,
} from "../ipc/m3a-auto-fit-shapes";
import type { Unsubscribe } from "../ipc/client";

import { isToastSurfaceEmpty, type ToastView, type RetainedView } from "./toast-view-types";
import type { ToastHeightBaseline } from "./toast-height-reporter";
export * from "./toast-view-types";

import type { ToastControllerDeps, Target, SurfaceMark, Retained } from "./toast-controller-types";
export type { ToastControllerDeps, Target, SurfaceMark, Retained } from "./toast-controller-types";

import { sameMark, defaultTimer, SYNC_RETRY_DELAYS_MS } from "./toast-controller-utils";
export { SYNC_RETRY_DELAYS_MS } from "./toast-controller-utils";

export abstract class ToastControllerBase {
  protected readonly client: AutoFitToastClient;
  protected readonly now: () => number;
  protected readonly setTimer: (callback: () => void, delayMs: number) => () => void;
  protected readonly undoneHoldMs: number;
  protected readonly fadeMs: () => number;
  protected readonly onError: (operation: string, error: unknown) => void;

  protected toast: AutoFitToastSnapshot | null = null;
  protected high: ToastHighWater | null = null;
  protected pullPending = false;
  /**
   * 是否已拿到后端的权威结果（首次拉取成功，或接受过一条推送）。
   * 订阅或首次拉取失败时为 false：此时的“没有提示”只是不知道，不能据此让宿主隐藏窗口。
   */
  protected synced = false;
  /** 叠放里保留的较早提示，旧的在前。 */
  protected retained: Retained[] = [];
  protected retainedCache: readonly RetainedView[] = [];
  protected lastSynced = false;
  protected syncRetries = 0;
  protected cancelSyncRetry: (() => void) | null = null;
  protected pushAdvancedDuringSync = false;
  /** 本地截止定时器已触发并隐藏的修订；新修订到来即失效。 */
  protected hiddenByTimerRevision: number | null = null;
  protected cancelExpiry: (() => void) | null = null;

  protected undoTarget: Target | null = null;
  protected openTarget: Target | null = null;
  protected undone: { toastId: string; leaving: boolean; done: boolean } | null = null;
  protected cancelUndone: (() => void) | null = null;

  /** 指针是否在卡片上。悬停意图由它与快照的 held 推出：在上且未保活 → hold；不在且已保活 → release。 */
  protected pointerInside = false;
  /** 在途的悬停请求（同一时刻最多一条）。 */
  protected hoverInFlight: AutoFitHoldAction | null = null;
  protected pendingHoldToastId: string | null = null;
  protected pendingHoldLeaveAt: number | undefined;
  protected pendingHoldReenterAt: number | undefined;
  protected expiredAwaitingHold: Retained | null = null;
  /** 悬停请求连续被判 stale 的次数；到 2 次停止补发，等下一次指针事件，防止异常情况下空转。 */
  protected hoverStaleCount = 0;
  /** 用户点的命令没能发到后端（IPC 失败）：在对应那一版提示上给一句可再试的说明。 */
  protected sendFailure: { toastId: string; revision: number; command: "undo" | "open_main" } | null = null;

  /** 空面隐藏通知是否可用：任一次调用失败即置 false，之后不再调用（契约“兼容与后端超时兜底”）。 */
  protected surfaceReportAvailable = true;
  protected surfaceReportInFlight = false;
  /** 上一次报告的水位；同一水位只报告一次，对账后水位前进且仍为空面才再报。 */
  protected surfaceReportedMark: SurfaceMark | null = null;
  /** 已为其补报过空面的关闭卡（#214），每张最多一次。 */
  protected rereportedForDismiss = new Set<string>();
  /** 空面报告在途时收到关闭生效：响应回来后（未隐藏）清掉去重水位再补报。 */
  protected surfaceRearmAfterInFlight = false;
  /** 最近一次空面报告的结果是 still_active（只有此时关闭生效才需要补报）。 */
  protected surfaceLastStillActive = false;
  /**
   * 宿主最近一次说的是“提示面已空”（退场动画结束）还是“有内容”。控制器自己的视图在退场动画开始时就变空，
   * 只凭它补报会在新一轮还在淡出时提前隐藏窗口；补报必须等宿主确认空面。
   */
  protected hostSurfaceEmpty = false;
  /**
   * 会话代次：错会话对账后复位基线时加一。命令发出时记下代次，响应回来时代次已变就丢弃，
   * 旧会话迟到的响应不会在空基线上复活旧提示，也不会把同名 toastId 的新提示误判为已撤销。
   */
  protected sessionEpoch = 0;
  /** 错会话对账拉取的序号，只认最近一次发出的那条。 */
  protected reconcileToken = 0;
  /** 对账拉取在途期间是否丢过错会话推送：空拉取复位后要再可信拉取一次，免得丢掉新会话的首推。 */
  protected reconcilePending = false;
  protected wrongSessionPushDuringReconcile = false;

  /** 用户点 × 关过的 toastId（#214）：之后同一 toastId 的推送、拉取和迟到响应都不再显示。 */
  protected closedIds = new Set<string>();
  protected readonly endedRetained = new Map<string, number>();
  protected readonly olderPushes = new Map<string, AutoFitToastSnapshot>();
  protected readonly unconfirmedDismissed = new Set<string>();
  protected actionVersion = 0;
  protected readonly dismissVersions = new Map<string, number>();
  protected readonly acceptedUndo = new Map<string, AutoFitToastSnapshot>();
  /** 关闭命令可用；首次调用失败即停用，之后 × 只在本地移除。 */
  protected dismissAvailable = true;
  /** 租约（#214）：可用标志与下一次续租的定时器。 */
  protected leaseAvailable = true;
  protected cancelLease: (() => void) | null = null;

  /** #244 本文档代次（来自受信拉取，旧后端为 null）与定向快照唤醒计数。 */
  protected surfaceEpoch: string | null = null;
  protected surfaceGeneration = 0;
  /** 当前文档代次下是否有受信快照：拉回 null 且期间无推送时为假，此时不报高度（契约：无快照不报告）。 */
  protected epochHasSnapshot = false;
  protected pushWake = 0;
  /** 可信拉取确认已不存在的会话：之后迟到的该会话推送或响应一律当旧数据丢弃，可信拉取再拉回它才解除。 */
  protected retiredSessionId: string | null = null;
  protected readonly heightListeners = new Set<() => void>();
  protected unsubscribe: Unsubscribe | null = null;
  protected disposed = false;
  protected readonly listeners = new Set<(view: ToastView) => void>();
  protected lastView: ToastView = { kind: "hidden" };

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
  protected async syncOnce(): Promise<void> {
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
    if (this.synced && this.surfaceEpoch !== null) {
      // 已接受推送但尚未获取宿主代次时，仍需可信拉取。
      return;
    }
    this.pullPending = true;
    this.pushAdvancedDuringSync = false;
    const wakeAtPull = this.pushWake;
    const sessionAtPull = this.sessionEpoch;
    const actionAtPull = this.actionVersion;
    const tokenAtPull = this.reconcileToken;
    try {
      const response = await this.client.getToastState();
      if (!this.disposed && sessionAtPull === this.sessionEpoch && tokenAtPull === this.reconcileToken) {
        this.adoptEpoch(response.surfaceEpoch, response.toast !== null, wakeAtPull);
        this.applyPull(response.toast);
        this.applyReconnectFailures(response.retainedFailures, actionAtPull, true);
        this.armLease();
        this.tryReportSurfaceEmpty();
        this.notifyHeight();
        if (response.surfaceEpoch === undefined && this.client.hasInjectedSurfaceEpoch?.()) {
          this.scheduleSyncRetry();
        }
      } else {
        this.pullPending = false;
      }
    } catch (error) {
      this.pullPending = false;
      this.onError("get_auto_fit_toast_state", error);
      this.scheduleSyncRetry();
    }
  }

  protected scheduleSyncRetry(): void {
    const awaitingEpoch = this.surfaceEpoch === null && this.client.hasInjectedSurfaceEpoch?.() === true;
    if (this.disposed || (this.synced && !awaitingEpoch) || this.cancelSyncRetry !== null) {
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
    this.expiredAwaitingHold = null;
    this.pendingHoldToastId = null;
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
  protected decide(incoming: AutoFitToastSnapshot): ReturnType<typeof decideToast> {
    if (incoming.sessionId === this.retiredSessionId) {
      return "stale";
    }
    return decideToast(this.high, null, incoming, false);
  }

  /** 受信拉取带回文档代次；有快照，或拉取期间已接受过推送，才算这一代次下有快照。 */
  protected adoptEpoch(surfaceEpoch: string | undefined, hasSnapshot: boolean, wakeAtPull: number): void {
    if (this.surfaceEpoch !== (surfaceEpoch ?? null)) {
      if (this.surfaceEpoch !== null) {
        this.surfaceGeneration += 1;
        this.undoTarget = null;
      }
      this.hoverInFlight = null;
      this.pendingHoldToastId = null;
      this.expiredAwaitingHold = null;
    }
    if (this.surfaceEpoch !== null && this.surfaceEpoch !== (surfaceEpoch ?? null)) {
      this.surfaceReportInFlight = false;
      this.surfaceReportedMark = null;
      this.surfaceRearmAfterInFlight = false;
      this.cancelLease?.();
      this.cancelLease = null;
    }
    this.surfaceEpoch = surfaceEpoch ?? null;
    this.epochHasSnapshot = hasSnapshot || this.pushWake !== wakeAtPull;
  }

  protected notifyHeight(): void {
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

  protected tryReportSurfaceEmpty(): void {
    if (
      this.disposed ||
      !this.surfaceReportAvailable ||
      this.surfaceReportInFlight ||
      !this.synced ||
      this.surfaceEpoch === null ||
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
    const sent = { sessionId: high.sessionId, surfaceEpoch: this.surfaceEpoch, lastToastSeq: high.toastSeq, lastRevision: high.revision };
    const epoch = this.sessionEpoch;
    const surfaceEpoch = this.surfaceEpoch;
    this.surfaceReportedMark = mark;
    this.surfaceReportInFlight = true;
    this.client.reportToastSurfaceEmpty(sent).then(
      (response) => {
        if (this.disposed || epoch !== this.sessionEpoch || surfaceEpoch !== this.surfaceEpoch) {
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
        if (this.disposed || epoch !== this.sessionEpoch || surfaceEpoch !== this.surfaceEpoch) return;
        this.surfaceReportInFlight = false;
        this.surfaceReportAvailable = false;
        this.onError("report_toast_surface_empty", error);
      },
    );
  }

  protected applySurfaceResponse(response: ReportToastSurfaceEmptyResponse, sent: ReportToastSurfaceEmptyRequest): void {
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
  protected reconcileSession(sentMark: SurfaceMark | null): Promise<void> {
    const epoch = this.sessionEpoch;
    this.reconcileToken += 1;
    const token = this.reconcileToken;
    this.reconcilePending = true;
    this.wrongSessionPushDuringReconcile = false;
    const wakeAtPull = this.pushWake;
    const actionAtPull = this.actionVersion;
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
          this.applyReconnectFailures(pulled.retainedFailures, actionAtPull, true);
          this.armLease();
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
  protected isolateSession(): void {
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
    this.expiredAwaitingHold = null;
    this.pendingHoldToastId = null;
    this.sendFailure = null;
    this.hiddenByTimerRevision = null;
    this.cancelExpiry?.();
    this.cancelExpiry = null;
    this.closedIds = new Set();
    this.endedRetained.clear();
    this.olderPushes.clear();
    this.dismissVersions.clear();
    this.acceptedUndo.clear();
    this.unconfirmedDismissed.clear();
    this.clearUndone();
    this.resetHover();
  }

  protected abstract armLease(): void;
  protected abstract applyReconnectFailures(failures: AutoFitToastSnapshot[] | undefined, actionAtPull?: number, fromPull?: boolean): void;
  abstract applyPush(incoming: AutoFitToastSnapshot): void;
  abstract applyPull(incoming: AutoFitToastSnapshot | null): void;
  protected abstract accept(incoming: AutoFitToastSnapshot): void;
  protected abstract clearUndone(): void;
  protected abstract noteDismissLanded(incoming: AutoFitToastSnapshot): void;
  protected abstract render(): void;
  protected abstract resetHover(): void;
  protected abstract updateRetained(incoming: AutoFitToastSnapshot): boolean;
}
