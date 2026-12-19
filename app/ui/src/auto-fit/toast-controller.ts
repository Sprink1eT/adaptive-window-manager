import { ToastControllerBase, MAX_STACKED_TOASTS, isToastSurfaceEmpty, type CountdownSource, type ToastView, type RetainedView, type Retained, type Target } from "./toast-controller-base";
export * from "./toast-controller-base";
import { decideToast, highWaterOf } from "../ipc/m3a-auto-fit-ordering";
import { TOAST_SURFACE_LEASE_INTERVAL_MAX_MS, type AutoFitToastHold, type AutoFitToastSnapshot, type AutoFitHoldAction, type DismissAutoFitToastResponse } from "../ipc/m3a-auto-fit-shapes";
import { holdTimeline, releaseTimeline, type ToastTimeline } from "./toast-timeline";

export class AutoFitToastController extends ToastControllerBase {
  /** 见 synced：只有为 true 时，视图的“不可见”才可以让宿主隐藏窗口。 */
  isSynced(): boolean {
    return this.synced;
  }


  /** 空面隐藏通知的当前状态（测试与诊断用）。 */
  surfaceReportState(): { available: boolean; inFlight: boolean } {
    return { available: this.surfaceReportAvailable, inFlight: this.surfaceReportInFlight };
  }


  // ---- 用户意图 ----

  /** 鼠标进入：请求暂停倒计时（一次最多 30 秒，重复进入不续期，#214）。 */
  pointerEnter(): void {
    if (this.hoverInFlight === "hold" && this.pendingHoldLeaveAt !== undefined && this.pendingHoldReenterAt === undefined) this.pendingHoldReenterAt = this.now();
    this.pointerInside = true;
    this.hoverStaleCount = 0;
    this.pumpHover();
  }

  /** 鼠标离开：请求释放（暂停未满 30 秒时从冻结的剩余接着倒数，#214）。 */
  pointerLeave(): void {
    if (this.hoverInFlight === "hold") {
      if (this.pendingHoldReenterAt !== undefined) this.pendingHoldToastId = null;
      else this.pendingHoldLeaveAt = this.now();
    }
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

  protected stepRetained(
    toastId: string,
    step: (timeline: ToastTimeline, nowMs: number) => ReturnType<typeof holdTimeline>,
  ): void {
    const entry = this.retained.find((item) => item.kind === "superseded" && item.snapshot.toastId === toastId);
    if (entry === undefined || entry.timeline === null) {
      return;
    }
    const at = this.now();
    entry.localTimelineTouched = true;
    if (step === releaseTimeline && entry.timeline.hold === null) {
      entry.pendingLeaveAtMs = at;
    }
    const next = step(entry.timeline, at);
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
    this.actionVersion += 1;
    this.closedIds.add(toast.toastId);
    this.dismissVersions.set(toast.toastId, this.actionVersion);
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
    this.actionVersion += 1;
    this.closedIds.add(toastId);
    this.dismissVersions.set(toastId, this.actionVersion);
    this.render();
    if (entry.kind === "failed") {
      this.sendDismiss(entry.snapshot, 1);
    }
  }

  /** 发关闭命令；stale_state 且同一卡仍未关闭时按新修订补发一次，最多两次。 */
  protected sendDismiss(snapshot: AutoFitToastSnapshot, attempt: number): void {
    const dismiss = this.client.dismissToast;
    if (dismiss === undefined || !this.dismissAvailable) {
      if (snapshot.phase === "undo_failed") this.unconfirmedDismissed.add(snapshot.toastId);
      return;
    }
    const target = { toastId: snapshot.toastId, toastSeq: snapshot.toastSeq };
    const epoch = this.sessionEpoch;
    const surfaceEpoch = this.surfaceEpoch;
    dismiss
      .call(this.client, {
        sessionId: snapshot.sessionId,
        toastId: snapshot.toastId,
        undoToken: snapshot.undoToken,
        expectedRevision: snapshot.revision,
      })
      .then(
        (response: DismissAutoFitToastResponse) => {
          if (this.disposed || epoch !== this.sessionEpoch || surfaceEpoch !== this.surfaceEpoch) {
            return;
          }
          const incoming = response.toast;
          if (response.result === "stale_state" && snapshot.phase === "undo_failed" &&
              (incoming === null || incoming.toastId !== target.toastId)) {
            this.unconfirmedDismissed.add(snapshot.toastId);
          }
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
            } else if (response.result === "stale_state" && attempt >= 2 && snapshot.phase === "undo_failed") {
              this.unconfirmedDismissed.add(snapshot.toastId);
            }
          }
          this.render();
        },
        (error: unknown) => {
          if (this.disposed || epoch !== this.sessionEpoch || surfaceEpoch !== this.surfaceEpoch) {
            return;
          }
          if (snapshot.phase === "undo_failed") this.unconfirmedDismissed.add(snapshot.toastId);
          if (typeof error === "object" && error !== null && "code" in error && error.code === "not_implemented" &&
              "command" in error && error.command === "dismiss_auto_fit_toast") {
            this.dismissAvailable = false;
          }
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
    const surfaceGeneration = this.surfaceGeneration;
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
          if (this.disposed || epoch !== this.sessionEpoch || surfaceGeneration !== this.surfaceGeneration || this.undoTarget !== target) {
            return;
          }
          this.undoTarget = null;
          if (response.result === "undone" && response.toast?.toastId === target.toastId) {
            this.markUndone(target.toastId);
          }
          const failed = response.toast;
          if (response.result === "undo_failed_retry_required" && failed !== null && failed.sessionId === toast.sessionId &&
              failed.toastId === target.toastId && failed.toastSeq === target.toastSeq && failed.undoToken === toast.undoToken &&
              failed.revision > sentRevision) this.applyReconnectFailures([failed]);
          this.applyResponse(response.toast, target);
        },
        (error: unknown) => {
          if (this.disposed || epoch !== this.sessionEpoch || surfaceGeneration !== this.surfaceGeneration || this.undoTarget !== target) {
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

  /** 重连列表只补当前可信水位前的失败卡；缺列表不推断已关闭。 */
  protected applyReconnectFailures(failures: AutoFitToastSnapshot[] | undefined, actionAtPull = this.actionVersion, fromPull = false): void {
    if (failures === undefined || this.high === null) return;
    for (const pulled of failures) {
      if ((this.dismissVersions.get(pulled.toastId) ?? 0) > actionAtPull) continue;
      const newer = this.olderPushes.get(pulled.toastId);
      const snapshot = newer !== undefined && newer.sessionId === pulled.sessionId && newer.toastSeq === pulled.toastSeq &&
        newer.undoToken === pulled.undoToken && newer.revision > pulled.revision ? newer : pulled;
      if (fromPull && snapshot.sessionId === this.high.sessionId && this.unconfirmedDismissed.has(snapshot.toastId) &&
          (this.endedRetained.get(snapshot.toastId) ?? 0) < snapshot.revision) {
        this.closedIds.delete(snapshot.toastId);
        this.unconfirmedDismissed.delete(snapshot.toastId);
      }
      if (snapshot.sessionId !== this.high.sessionId || snapshot.toastSeq > this.high.toastSeq ||
          snapshot.phase !== "undo_failed" || snapshot.dismissed === true || this.closedIds.has(snapshot.toastId) || (this.endedRetained.get(snapshot.toastId) ?? 0) >= snapshot.revision ||
          snapshot.toastId === this.toast?.toastId) continue;
      const existing = this.retained.find((entry) => entry.snapshot.toastId === snapshot.toastId);
      if (existing !== undefined) {
        if (snapshot.sessionId === existing.snapshot.sessionId && snapshot.toastSeq === existing.snapshot.toastSeq &&
            snapshot.undoToken === existing.snapshot.undoToken && snapshot.revision > existing.snapshot.revision) {
          if (existing.kind === "superseded") {
            existing.cancelTimer?.();
            existing.cancelTimer = null;
            existing.kind = "failed";
            existing.timeline = null;
          }
          existing.snapshot = snapshot;
          existing.sendFailed = false;
        }
        continue;
      }
      this.retained.push({snapshot, kind:"failed", cancelTimer:null, openPending:false, sendFailed:false, timeline:null, lifetimeMs:undefined});
    }
    this.retained.sort((a,b) => a.snapshot.toastSeq - b.snapshot.toastSeq);
    this.render();
  }

  // ---- 后端来的快照 ----

  applyPush(incoming: AutoFitToastSnapshot): void {
    if (this.high !== null && incoming.sessionId === this.high.sessionId && incoming.toastSeq < this.high.toastSeq &&
        (incoming.phase === "undo_failed" || incoming.phase === "closed" || incoming.dismissed === true)) {
      const previous = this.olderPushes.get(incoming.toastId);
      if (previous === undefined || incoming.revision > previous.revision) this.olderPushes.set(incoming.toastId, incoming);
    }
    if (this.high !== null && incoming.sessionId === this.high.sessionId && incoming.toastSeq < this.high.toastSeq &&
        (incoming.phase === "closed" || incoming.dismissed === true)) {
      this.endedRetained.set(incoming.toastId, Math.max(this.endedRetained.get(incoming.toastId) ?? 0, incoming.revision));
    }
    this.noteDismissLanded(incoming);
    const accepted = this.acceptedUndo.get(incoming.toastId);
    if (incoming.phase === "undo_failed" && !this.retained.some((item) => item.kind === "failed" && item.snapshot.toastId === incoming.toastId) &&
        accepted !== undefined && incoming.sessionId === accepted.sessionId &&
        incoming.toastSeq === accepted.toastSeq && incoming.undoToken === accepted.undoToken && incoming.revision > accepted.revision) {
      this.applyReconnectFailures([incoming]);
    }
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
      if (incoming.phase === "consumed") {
        this.acceptedUndo.clear();
        this.acceptedUndo.set(incoming.toastId, incoming);
      }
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
  protected noteDismissLanded(incoming: AutoFitToastSnapshot): void {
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
  protected isSameRoundExpiryAfterReport(incoming: AutoFitToastSnapshot): boolean {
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

  protected applyResponse(incoming: AutoFitToastSnapshot | null, target: Target): void {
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

  protected accept(incoming: AutoFitToastSnapshot): void {
    if (incoming.phase === "closed" || incoming.dismissed === true) {
      this.endedRetained.set(incoming.toastId, Math.max(this.endedRetained.get(incoming.toastId) ?? 0, incoming.revision));
    }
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
      if (this.expiredAwaitingHold?.snapshot.toastId !== previous?.toastId) this.expiredAwaitingHold = null;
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
  protected retire(old: AutoFitToastSnapshot, wasVisible: boolean, terminal: AutoFitToastSnapshot | null): void {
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
      if (old.phase === "shown" && deadline !== null && this.pendingHoldToastId === old.toastId && !this.closedIds.has(old.toastId)) {
        this.expiredAwaitingHold = { snapshot: terminal ?? old, kind: "superseded", cancelTimer: null,
          openPending: false, sendFailed: false, timeline: { expiresAtMs: deadline, hold: old.hold ?? null }, lifetimeMs: old.lifetimeMs, pendingLeaveAtMs: this.pendingHoldLeaveAt, pendingReenterAtMs: this.pendingHoldReenterAt };
      }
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
      pendingLeaveAtMs: this.pendingHoldToastId === old.toastId ? this.pendingHoldLeaveAt : undefined,
      pendingReenterAtMs: this.pendingHoldToastId === old.toastId ? this.pendingHoldReenterAt : undefined,
    };
    this.armRetainedTimer(entry);
    this.retained.push(entry);
  }

  /** 旧普通卡到本地截止时移出叠放；截止随本地暂停变化，每次重排。 */
  protected armRetainedTimer(entry: Retained): void {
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
        // 未确认的暂停不能延长展示；保留不可见证据以便核验迟到回执。
        if (this.pendingHoldToastId === entry.snapshot.toastId) this.expiredAwaitingHold = entry;
        this.render();
      },
      Math.max(0, timeline.expiresAtMs - this.now()),
    );
  }

  /** 给即将显示的 incoming 条腾位：超出上限时移出最旧的非失败提示；全是失败保留态时不移。 */
  protected evictFor(incoming: number): void {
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
  protected updateRetained(incoming: AutoFitToastSnapshot): boolean {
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

  protected computeRetained(): readonly RetainedView[] {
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

  protected armExpiry(): void {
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
  protected expiryFired(key: { toastId: string; revision: number; expiresAtMs: number }): void {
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

  protected markUndone(toastId: string): void {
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
  protected resetHover(): void {
    this.pointerInside = false;
    this.hoverStaleCount = 0;
  }

  protected clearUndone(): void {
    this.cancelUndone?.();
    this.cancelUndone = null;
    this.undone = null;
  }

  // ---- 悬停：同一时刻只有一条在途，响应回来后按最新意图补发 ----

  protected pumpHover(): void {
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
    const surfaceEpoch = this.surfaceEpoch;
    const surfaceGeneration = this.surfaceGeneration;
    this.hoverInFlight = action;
    if (action === "hold") { this.pendingHoldToastId = target.toastId; this.pendingHoldLeaveAt = undefined; this.pendingHoldReenterAt = undefined; }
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
          if (epoch !== this.sessionEpoch || surfaceEpoch !== this.surfaceEpoch || surfaceGeneration !== this.surfaceGeneration) {
            return;
          }
          this.hoverInFlight = null;
          if (this.disposed) {
            return;
          }
          this.hoverStaleCount = response.result === "stale_state" ? this.hoverStaleCount + 1 : 0;
          const incoming = response.toast;
          const retained = this.retained.find((item) => item.kind === "superseded" && item.snapshot.toastId === target.toastId && item.snapshot.toastSeq === target.toastSeq && item.snapshot.sessionId === toast.sessionId)
            ?? (this.expiredAwaitingHold?.snapshot.toastId === target.toastId ? this.expiredAwaitingHold : undefined);
          const pendingHoldMatches = this.pendingHoldToastId === target.toastId;
          this.pendingHoldToastId = null;
          this.expiredAwaitingHold = null;
          if (action === "hold" && pendingHoldMatches && response.result === "held" && incoming !== null &&
              incoming.sessionId === toast.sessionId && incoming.toastId === target.toastId &&
              incoming.toastSeq === target.toastSeq && incoming.undoToken === toast.undoToken &&
              incoming.revision === toast.revision + 1 && incoming.held && incoming.hold !== undefined &&
              incoming.expiresAtMs !== null && retained?.timeline !== null && retained !== undefined &&
              retained.timeline.hold === null && retained.timeline.expiresAtMs === toast.expiresAtMs &&
              !this.closedIds.has(target.toastId) &&
              (!retained.localTimelineTouched || retained.pendingLeaveAtMs !== undefined)) {
            const timeline = { expiresAtMs: incoming.expiresAtMs, hold: incoming.hold };
            retained.timeline = retained.pendingLeaveAtMs === undefined
              ? timeline
              : releaseTimeline(timeline, retained.pendingLeaveAtMs).timeline;
            if (retained.pendingReenterAtMs !== undefined) {
              retained.timeline = holdTimeline(retained.timeline, retained.pendingReenterAtMs).timeline;
            }
            // 只有真实截止尚未到且未被更新卡挤出时，才恢复已确认仍有效的旧卡。
            if (!this.retained.includes(retained) && retained.timeline.expiresAtMs > this.now() &&
                this.retained.length === 0 && !this.closedIds.has(target.toastId)) this.retained.push(retained);
            if (this.retained.includes(retained)) this.armRetainedTimer(retained);
            this.render();
          }
          this.applyResponse(response.toast, target);
          this.pumpHover();
        },
        (error: unknown) => {
          if (epoch !== this.sessionEpoch || surfaceEpoch !== this.surfaceEpoch || surfaceGeneration !== this.surfaceGeneration) {
            return;
          }
          this.hoverInFlight = null;
          this.pendingHoldToastId = null;
          this.expiredAwaitingHold = null;
          // 停止补发，等下一次指针事件再试；不打扰用户。
          this.hoverStaleCount = 2;
          this.onError("set_auto_fit_toast_hold", error);
        },
      );
  }

  // ---- 视图 ----

  protected computeView(): ToastView {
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

  protected render(): void {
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
  protected armLease(): void {
    const needed =
      this.leaseAvailable &&
      this.client.renewToastSurfaceLease !== undefined &&
      this.synced &&
      this.high !== null &&
      this.surfaceEpoch !== null &&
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

  protected renewLease(): void {
    this.cancelLease = null;
    const renew = this.client.renewToastSurfaceLease;
    const high = this.high;
    if (this.disposed || renew === undefined || high === null || this.surfaceEpoch === null || !this.leaseAvailable) {
      return;
    }
    const surfaceEpoch = this.surfaceEpoch;
    const sessionEpoch = this.sessionEpoch;
    renew
      .call(this.client, { sessionId: high.sessionId, surfaceEpoch: this.surfaceEpoch, lastToastSeq: high.toastSeq, lastRevision: high.revision })
      .then(
        () => undefined,
        (error: unknown) => {
          if (this.disposed || surfaceEpoch !== this.surfaceEpoch || sessionEpoch !== this.sessionEpoch) return;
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
