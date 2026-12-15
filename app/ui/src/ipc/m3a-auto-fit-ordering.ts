// M3a 提示判序（生产与测试共用，#171）：按契约“消费端同步语义”第 2、3 条，
// 用 (sessionId, toastSeq, revision) 字典序决定一份提示快照能否取代当前基线。
// 测试里的参考状态机（m3a-auto-fit-consumer.ts）与提示窗控制器都调这一个函数，
// 共享样例的 state_scenarios 因此同时锁住了生产判序，不会出现两套规则。
// 只用 toastSeq / revision 判序，绝不用 issuedAtMs、expiresAtMs 等毫秒时间戳。
import type { AutoFitToastSnapshot } from "./m3a-auto-fit-shapes";

/** 当前已接受提示的高水位：只存判序所需字段。 */
export interface ToastHighWater {
  sessionId: string;
  toastId: string;
  toastSeq: number;
  revision: number;
  /** 非 shown 即视为终态（含 undo_failed 保留态），终态同轮不得被 shown 复活。 */
  terminal: boolean;
}

/**
 * accept：取代基线；duplicate：同轮同修订；stale：旧轮或旧修订；
 * wrong-session：会话不合且本次来源不允许切会话；resurrect：终态提示被 shown 复活。
 */
export type ToastDecision = "accept" | "duplicate" | "stale" | "wrong-session" | "resurrect";

/**
 * 判定一份提示快照。
 * - high：当前高水位，没有时为 null；
 * - knownSessionId：其他聚合（开关快照）已知的会话，用于首帧拒绝错会话推送；
 * - allowSessionReset：只有本代次可信拉取才允许切换会话（推送与命令响应都不允许）。
 */
export function decideToast(
  high: ToastHighWater | null,
  knownSessionId: string | null,
  incoming: AutoFitToastSnapshot,
  allowSessionReset: boolean,
): ToastDecision {
  if (high === null) {
    return knownSessionId !== null && incoming.sessionId !== knownSessionId ? "wrong-session" : "accept";
  }
  if (incoming.sessionId !== high.sessionId) {
    return allowSessionReset ? "accept" : "wrong-session";
  }
  if (incoming.toastId === high.toastId && incoming.toastSeq === high.toastSeq) {
    if (high.terminal && incoming.phase === "shown") {
      return "resurrect";
    }
    if (incoming.revision < high.revision) {
      return "stale";
    }
    return incoming.revision === high.revision ? "duplicate" : "accept";
  }
  return incoming.toastSeq <= high.toastSeq ? "stale" : "accept";
}

/** 由已接受的快照生成新的高水位。 */
export function highWaterOf(incoming: AutoFitToastSnapshot): ToastHighWater {
  return {
    sessionId: incoming.sessionId,
    toastId: incoming.toastId,
    toastSeq: incoming.toastSeq,
    revision: incoming.revision,
    terminal: incoming.phase !== "shown",
  };
}
