// 提示卡本地时间线（#214，纯函数）：悬停暂停的算术与倒计时显示。
// 当前卡的暂停由后端算（set_auto_fit_toast_hold），旧卡被取代后由前端用同一算术接着算；
// 两边的数值由共享样例 m3a-toast-hover-v1.json 的 hold_cases 与 display_cases 锁定。
// 本地时钟只用来画和隐藏，不推进相位。
import { AUTO_FIT_HOLD_PAUSE_CAP_MS, type AutoFitToastHold } from "../ipc/m3a-auto-fit-shapes";

/** 一张卡的倒计时状态：截止时刻与（若在悬停）本次暂停。 */
export interface ToastTimeline {
  expiresAtMs: number;
  hold: AutoFitToastHold | null;
}

export type TimelineStep =
  | { kind: "held" | "already_held" | "released" | "already_released"; timeline: ToastTimeline }
  | { kind: "expired"; timeline: ToastTimeline };

/** 进入卡片：没在暂停时开始一次最长 30 秒的暂停；正在暂停时不续期。 */
export function holdTimeline(timeline: ToastTimeline, nowMs: number): TimelineStep {
  if (timeline.hold !== null) {
    if (nowMs >= timeline.expiresAtMs) {
      return { kind: "expired", timeline: { expiresAtMs: timeline.expiresAtMs, hold: null } };
    }
    return { kind: "already_held", timeline };
  }
  if (nowMs >= timeline.expiresAtMs) {
    return { kind: "expired", timeline };
  }
  const remainingMs = timeline.expiresAtMs - nowMs;
  const resumeAtMs = nowMs + AUTO_FIT_HOLD_PAUSE_CAP_MS;
  return {
    kind: "held",
    timeline: {
      expiresAtMs: resumeAtMs + remainingMs,
      hold: { startedAtMs: nowMs, resumeAtMs, remainingMs },
    },
  };
}

/** 离开卡片：暂停未满 30 秒时从冻结的剩余接着倒数；满了就保持已恢复的截止。 */
export function releaseTimeline(timeline: ToastTimeline, nowMs: number): TimelineStep {
  if (nowMs >= timeline.expiresAtMs) {
    return { kind: "expired", timeline: { expiresAtMs: timeline.expiresAtMs, hold: null } };
  }
  const hold = timeline.hold;
  if (hold === null) {
    return { kind: "already_released", timeline };
  }
  const expiresAtMs = nowMs < hold.resumeAtMs ? nowMs + hold.remainingMs : timeline.expiresAtMs;
  return { kind: "released", timeline: { expiresAtMs, hold: null } };
}

export interface ToastCountdown {
  /** 剩余毫秒；失败卡（没有截止）为 null。 */
  remainingMs: number | null;
  /** 悬停中且未满 30 秒：数字与条都不动。 */
  frozen: boolean;
  /** 倒计时条比例 0~1；没有 lifetimeMs 或没有截止时为 null（不画条）。 */
  barFraction: number | null;
}

/** 按契约参考算法算某一时刻的显示值。 */
export function toastCountdown(
  input: { expiresAtMs: number | null; hold?: AutoFitToastHold | null; lifetimeMs?: number },
  nowMs: number,
): ToastCountdown {
  if (input.expiresAtMs === null) {
    return { remainingMs: null, frozen: false, barFraction: null };
  }
  const hold = input.hold ?? null;
  const frozen = hold !== null && nowMs < hold.resumeAtMs;
  const remainingMs = frozen ? hold.remainingMs : Math.max(0, input.expiresAtMs - nowMs);
  const barFraction =
    input.lifetimeMs === undefined ? null : Math.min(1, Math.max(0, remainingMs / input.lifetimeMs));
  return { remainingMs, frozen, barFraction };
}
