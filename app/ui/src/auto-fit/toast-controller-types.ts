import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";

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

export interface Target {
  toastId: string;
  toastSeq: number;
}

/** 空面报告去重用的水位。 */
export interface SurfaceMark {
  sessionId: string;
  toastSeq: number;
  revision: number;
}
