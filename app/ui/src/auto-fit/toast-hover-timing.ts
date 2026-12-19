import { AUTO_FIT_HOLD_PAUSE_CAP_MS, type AutoFitToastHold } from "../ipc/m3a-auto-fit-shapes";
import { holdTimeline, type ToastTimeline } from "./toast-timeline";

export type HeldToastTimeline = ToastTimeline & { hold: AutoFitToastHold };

/** 第一段以服务端暂停起点为准；后续只累计倒计时实际走过的时间。 */
export class PendingHoverTiming {
  private firstLeaveAt: number | undefined;
  private segmentAt = 0;
  private elapsedMs = 0;
  inside = true;

  move(inside: boolean, nowMs: number): void {
    if (inside === this.inside) return;
    if (this.firstLeaveAt === undefined) {
      this.firstLeaveAt = nowMs;
    } else {
      const pausedMs = this.inside ? AUTO_FIT_HOLD_PAUSE_CAP_MS : 0;
      this.elapsedMs += Math.max(0, nowMs - this.segmentAt - pausedMs);
    }
    this.segmentAt = nowMs;
    this.inside = inside;
  }

  resolve(confirmed: HeldToastTimeline): ToastTimeline {
    if (this.firstLeaveAt === undefined) return confirmed;
    const { hold } = confirmed;
    // 离开早于原生受理时，第一段没有实际暂停，不能先扣一遍受理前的时间。
    const firstPauseMs = Math.max(0, Math.min(this.firstLeaveAt, hold.resumeAtMs) - hold.startedAtMs);
    const remainingMs = hold.startedAtMs + hold.remainingMs + firstPauseMs - this.firstLeaveAt - this.elapsedMs;
    const running = { expiresAtMs: this.segmentAt + Math.max(0, remainingMs), hold: null };
    return this.inside ? holdTimeline(running, this.segmentAt).timeline : running;
  }
}
