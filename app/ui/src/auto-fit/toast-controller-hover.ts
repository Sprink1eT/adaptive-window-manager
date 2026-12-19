import type { AutoFitHoldAction, AutoFitToastSnapshot, GetAutoFitToastStateResponse } from "../ipc/m3a-auto-fit-shapes";
import { MAX_STACKED_TOASTS, type Retained, type Target } from "./toast-controller-base";
import { ToastControllerView } from "./toast-controller-view";
import { PendingHoverTiming, type HeldToastTimeline } from "./toast-hover-timing";
import { holdTimeline, releaseTimeline } from "./toast-timeline";

interface HoverRequest {
  toast: AutoFitToastSnapshot;
  action: AutoFitHoldAction;
  timing: PendingHoverTiming | null;
  releaseFrom: HeldToastTimeline | null;
}

interface RetiredHold {
  request: HoverRequest;
  entry: Retained;
}

interface HoverBeforeEpochChange {
  request: HoverRequest;
  readback: "idle" | "reading" | "queued" | "trailing";
}

function sameCard(a: AutoFitToastSnapshot, b: AutoFitToastSnapshot): boolean {
  return a.sessionId === b.sessionId && a.toastId === b.toastId &&
    a.toastSeq === b.toastSeq && a.undoToken === b.undoToken;
}

function advancesHoverRevision(request: HoverRequest, incoming: AutoFitToastSnapshot): boolean {
  return sameCard(request.toast, incoming) && incoming.revision === request.toast.revision + 1 &&
    incoming.phase === "shown" && incoming.dismissed !== true;
}

function confirmedHold(request: HoverRequest, incoming: AutoFitToastSnapshot): HeldToastTimeline | null {
  const { toast } = request;
  if (request.action !== "hold" || !advancesHoverRevision(request, incoming) || !incoming.held ||
      incoming.hold === undefined || incoming.expiresAtMs === null ||
      incoming.hold.startedAtMs + incoming.hold.remainingMs !== toast.expiresAtMs) {
    return null;
  }
  return { expiresAtMs: incoming.expiresAtMs, hold: incoming.hold };
}

function confirmsHover(request: HoverRequest, incoming: AutoFitToastSnapshot): boolean {
  if (request.action === "hold") return confirmedHold(request, incoming) !== null;
  if (!advancesHoverRevision(request, incoming) || incoming.held || incoming.hold !== undefined ||
      request.releaseFrom === null) return false;
  const released = releaseTimeline(request.releaseFrom, incoming.changedAtMs);
  return released.kind === "released" && incoming.expiresAtMs === released.timeline.expiresAtMs;
}

export abstract class ToastControllerHover extends ToastControllerView {
  private pointerInside = false;
  private hoverStaleCount = 0;
  private currentHover: HoverRequest | null = null;
  // 已确认的 hold 仍需要把手势计时交给旧卡，但不再占用当前命令槽。
  private confirmedCurrentHold: HoverRequest | null = null;
  private hoverBeforeEpochChange: HoverBeforeEpochChange | null = null;
  // 提示面只保留一张旧普通卡；即使旧截止已到，也只保留这一个待确认位置。
  private retiredHold: RetiredHold | null = null;

  pointerEnter(toastId = this.toast?.toastId): void {
    this.moveCurrentPointer(toastId, true);
  }

  pointerLeave(toastId = this.toast?.toastId): void {
    this.moveCurrentPointer(toastId, false);
  }

  private moveCurrentPointer(toastId: string | undefined, inside: boolean): void {
    if (toastId === undefined || this.toast?.toastId !== toastId || this.toast.phase !== "shown") return;
    const request = this.currentHover;
    const now = this.now();
    if (request !== null && sameCard(request.toast, this.toast)) request.timing?.move(inside, now);
    const confirmed = this.confirmedCurrentHold;
    if (confirmed !== null && confirmedHold(confirmed, this.toast) !== null) confirmed.timing?.move(inside, now);
    if (this.pointerInside === inside) return;
    this.pointerInside = inside;
    this.hoverStaleCount = 0;
    this.pumpHover();
  }

  pointerEnterRetained(toastId: string): void {
    this.moveRetainedPointer(toastId, true);
  }

  pointerLeaveRetained(toastId: string): void {
    this.moveRetainedPointer(toastId, false);
  }

  private moveRetainedPointer(toastId: string, inside: boolean): void {
    const entry = this.retained.find((item) => item.kind === "superseded" && item.snapshot.toastId === toastId);
    if (entry?.timeline == null || (entry.pointerInside ?? false) === inside) return;
    const now = this.now();
    entry.pointerInside = inside;
    if (this.retiredHold?.entry === entry) this.retiredHold.request.timing?.move(inside, now);
    const next = (inside ? holdTimeline : releaseTimeline)(entry.timeline, now);
    entry.timeline = next.timeline;
    if (next.kind === "expired") {
      this.removeRetained(entry);
    } else {
      this.armRetainedTimer(entry);
    }
    this.render();
  }

  protected resetHover(): void {
    this.pointerInside = false;
    this.hoverStaleCount = 0;
  }

  protected clearHoverRequests(surfaceChanged = false): void {
    const old = this.currentHover ?? this.hoverBeforeEpochChange?.request;
    this.hoverBeforeEpochChange = surfaceChanged && old != null ? { request: old, readback: "idle" } : null;
    this.currentHover = null;
    this.confirmedCurrentHold = null;
    this.retiredHold = null;
  }

  protected pendingHoverAction(): AutoFitHoldAction | null {
    return this.currentHover?.action ?? null;
  }

  protected discardHoverFor(toastId: string): void {
    if (this.currentHover?.toast.toastId === toastId) this.currentHover = null;
    if (this.confirmedCurrentHold?.toast.toastId === toastId) this.confirmedCurrentHold = null;
    if (this.retiredHold?.request.toast.toastId === toastId) this.retiredHold = null;
    if (this.hoverBeforeEpochChange?.request.toast.toastId === toastId) this.hoverBeforeEpochChange = null;
  }

  protected advanceHoverRound(previous: AutoFitToastSnapshot | null): void {
    this.currentHover = null;
    this.confirmedCurrentHold = null;
    if (this.hoverBeforeEpochChange?.request.toast.toastId !== previous?.toastId) this.hoverBeforeEpochChange = null;
    if (this.retiredHold?.entry.snapshot.toastId !== previous?.toastId) this.retiredHold = null;
    this.resetHover();
  }

  /** 推送没有宿主代次。同卡同修订的旧请求也可能生成这份推送时，先回读这一代的状态。 */
  protected deferAmbiguousHoverPush(incoming: AutoFitToastSnapshot): boolean {
    const previous = this.hoverBeforeEpochChange;
    if (previous === null || !confirmsHover(previous.request, incoming)) return false;
    // 已转旧后无法回读旧卡的 hold；只等当前代发出的原命令回执。
    if (this.retiredHold !== null && sameCard(this.retiredHold.request.toast, incoming)) return true;
    if (this.toast === null || !sameCard(this.toast, incoming) || this.decide(incoming) !== "accept") return false;
    const epoch = this.surfaceEpoch;
    if (epoch === null) return true;
    if (previous.readback === "idle") this.readAmbiguousHover(previous, incoming, epoch, "reading");
    else if (previous.readback === "reading") previous.readback = "queued";
    return true;
  }

  private readAmbiguousHover(
    previous: HoverBeforeEpochChange,
    incoming: AutoFitToastSnapshot,
    epoch: string,
    readback: "reading" | "trailing",
  ): void {
    previous.readback = readback;
    const finish = (response?: GetAutoFitToastStateResponse) => {
      const queued = previous.readback === "queued";
      previous.readback = "idle";
      if (this.hoverBeforeEpochChange !== previous || this.surfaceEpoch !== epoch || this.toast === null ||
          !sameCard(this.toast, incoming) || this.decide(incoming) !== "accept") return;
      const toast = response?.toast;
      if (response?.surfaceEpoch === epoch && toast != null && confirmsHover(previous.request, toast)) {
        this.settleCurrentHover(toast);
        this.accept(toast);
      } else if (queued) {
        // 首次回读期间的新推送合并成一次补查，补查失败后等下一次有效推送。
        this.readAmbiguousHover(previous, incoming, epoch, "trailing");
      }
    };
    void this.client.getToastState().then(finish, () => finish());
  }

  /** 仅在推送通过现有判序或可信回读复核后结清，后续动作由最新指针意图决定。 */
  protected settleCurrentHover(incoming: AutoFitToastSnapshot): void {
    const request = this.currentHover;
    if (request === null || !confirmsHover(request, incoming)) return;
    this.currentHover = null;
    this.confirmedCurrentHold = request.action === "hold" ? request : null;
    this.hoverStaleCount = 0;
  }

  protected observeRetiredHover(incoming: AutoFitToastSnapshot): void {
    const retired = this.retiredHold;
    if (retired === null || !sameCard(retired.request.toast, incoming)) return;
    if (incoming.revision > retired.request.toast.revision &&
        (incoming.dismissed === true || (incoming.phase !== "shown" && incoming.phase !== "superseded"))) {
      this.retiredHold = null;
      return;
    }
    const confirmed = confirmedHold(retired.request, incoming);
    if (confirmed !== null) {
      this.confirmRetiredHold(retired, confirmed);
      this.render();
    }
  }

  /** 旧卡确认只更新展示，不能推进当前卡水位或发旧卡命令。 */
  private confirmRetiredHold(retired: RetiredHold, confirmed: HeldToastTimeline): void {
    this.retiredHold = null;
    const { entry, request } = retired;
    const now = this.now();
    if (entry.kind !== "superseded" || this.closedIds.has(entry.snapshot.toastId)) return;
    entry.timeline = request.timing?.resolve(confirmed) ?? confirmed;
    if (entry.timeline.expiresAtMs <= now) {
      this.removeRetained(entry);
    } else if (this.retained.includes(entry) || this.retained.length < MAX_STACKED_TOASTS - 1) {
      if (!this.retained.includes(entry)) this.retained.push(entry);
      this.armRetainedTimer(entry);
    }
  }

  protected retire(old: AutoFitToastSnapshot, wasVisible: boolean, terminal: AutoFitToastSnapshot | null): void {
    if (this.retained.some((entry) => entry.snapshot.toastId === old.toastId) || this.closedIds.has(old.toastId)) return;
    if (old.phase === "undo_failed" && old.failureCategory !== undefined && old.dismissed !== true) {
      this.retained.push({
        snapshot: old, kind: "failed", cancelTimer: null, openPending: false,
        sendFailed: false, timeline: null, lifetimeMs: undefined,
      });
      return;
    }
    if (old.phase !== "shown" || old.expiresAtMs === null) return;
    const projected = this.confirmedCurrentHold;
    const projectedHold = projected === null ? null : confirmedHold(projected, old);
    const request = projectedHold === null ? this.currentHover : projected;
    const known = projectedHold ?? (request === null ? null : confirmedHold(request, old));
    const pending = request !== null && request.timing !== null && sameCard(request.toast, old) &&
      (request.toast.revision === old.revision || known !== null) ? request : null;
    const now = this.now();
    const visible = wasVisible && now < old.expiresAtMs;
    if (!visible && pending === null) return;
    const confirmed = known ?? pending?.releaseFrom ?? null;
    const timeline = confirmed === null
      ? { expiresAtMs: old.expiresAtMs, hold: old.hold ?? null }
      : pending?.timing?.resolve(confirmed) ?? confirmed;
    const entry: Retained = {
      snapshot: terminal ?? old, kind: "superseded", cancelTimer: null, openPending: false,
      sendFailed: false, timeline,
      lifetimeMs: old.lifetimeMs, pointerInside: pending?.timing?.inside ?? this.pointerInside,
    };
    if ((visible || confirmed !== null) && timeline.expiresAtMs > now) {
      this.retained.push(entry);
      this.armRetainedTimer(entry);
    }
    if (pending !== null) {
      this.currentHover = null;
      this.retiredHold = confirmed === null ? { request: pending, entry } : null;
    }
  }

  private removeRetained(entry: Retained): void {
    entry.cancelTimer?.();
    entry.cancelTimer = null;
    this.retained = this.retained.filter((item) => item !== entry);
  }

  private armRetainedTimer(entry: Retained): void {
    entry.cancelTimer?.();
    const timeline = entry.timeline;
    if (timeline === null) return;
    entry.cancelTimer = this.setTimer(() => {
      if (entry.timeline !== timeline) return;
      this.removeRetained(entry);
      this.render();
    }, Math.max(0, timeline.expiresAtMs - this.now()));
  }

  /** 超出上限时移出最旧的普通卡；失败卡保留。 */
  protected evictFor(incoming: number): void {
    while (this.retained.length + incoming > MAX_STACKED_TOASTS) {
      const entry = this.retained.find((item) => item.kind === "superseded");
      if (entry === undefined) break;
      this.discardHoverFor(entry.snapshot.toastId);
      this.removeRetained(entry);
    }
    const pending = this.retiredHold;
    if (pending !== null && !this.retained.includes(pending.entry) &&
        this.retained.length + incoming >= MAX_STACKED_TOASTS) this.retiredHold = null;
  }

  protected pumpHover(): void {
    const toast = this.toast;
    if (this.currentHover !== null || toast === null || toast.phase !== "shown" ||
        this.lastView.kind !== "shown" || this.hoverStaleCount >= 2 || this.pointerInside === toast.held) return;
    const action = this.pointerInside ? "hold" : "release";
    const releaseFrom = action === "release" && toast.hold !== undefined && toast.expiresAtMs !== null
      ? { hold: toast.hold, expiresAtMs: toast.expiresAtMs } : null;
    const timing = action === "hold" || releaseFrom !== null ? new PendingHoverTiming() : null;
    if (action === "release") timing?.move(false, this.now());
    const request: HoverRequest = {
      toast, action, timing, releaseFrom,
    };
    this.currentHover = request;
    this.client.setToastHold({
      sessionId: toast.sessionId, toastId: toast.toastId, undoToken: toast.undoToken,
      expectedRevision: toast.revision, action,
    }).then(
      (response) => {
        const retired = this.retiredHold;
        if (retired?.request === request) {
          const confirmed = response.result === "held" && response.toast !== null
            ? confirmedHold(request, response.toast) : null;
          if (confirmed !== null) {
            this.confirmRetiredHold(retired, confirmed);
            this.render();
          } else {
            this.retiredHold = null;
          }
          return;
        }
        if (this.currentHover !== request) return;
        this.currentHover = null;
        this.hoverStaleCount = response.result === "stale_state" ? this.hoverStaleCount + 1 : 0;
        this.applyResponse(response.toast, toast);
        this.pumpHover();
      },
      (error: unknown) => {
        if (this.retiredHold?.request === request) this.retiredHold = null;
        if (this.currentHover !== request) return;
        this.currentHover = null;
        this.hoverStaleCount = 2;
        this.onError("set_auto_fit_toast_hold", error);
      },
    );
  }

  protected abstract applyResponse(incoming: AutoFitToastSnapshot | null, target: Target): void;
}
