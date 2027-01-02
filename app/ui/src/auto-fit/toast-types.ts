// 撤销提示控制器的共享类型、常量与纯比较辅助函数（由 toast-controller.ts 再导出）。
import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import type { AutoFitFailureCategory, FittedSize } from "../ipc/m3a-auto-fit-shapes";

/** 提示窗此刻该画的内容。 */
export type ToastView =
  | { kind: "hidden" }
  | { kind: "shown"; toastId: string; fittedSize: FittedSize | null; undoPending: boolean; sendFailed: boolean }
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
  | { kind: "superseded"; toastId: string }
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

/**
 * 订阅或首次拉取失败后的重试间隔（毫秒），共 4 次、约 15 秒内用完。
 * 第一次 1 秒：后端刚以不激活方式显示窗口、前端偶发失败时，用户几乎看不出延迟；
 * 之后翻倍，总时长 15 秒，长于一条普通提示的 10 秒寿命，提示到期后再重试没有意义。
 */
export const SYNC_RETRY_DELAYS_MS: readonly number[] = [1000, 2000, 4000, 8000];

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

export interface SendFailure {
  toastId: string;
  revision: number;
  command: "undo" | "open_main";
}

export interface UndoneState {
  toastId: string;
  leaving: boolean;
  done: boolean;
}

export function sameMark(a: SurfaceMark | null, b: SurfaceMark | null): boolean {
  return (
    a !== null && b !== null && a.sessionId === b.sessionId && a.toastSeq === b.toastSeq && a.revision === b.revision
  );
}

export function defaultTimer(callback: () => void, delayMs: number): () => void {
  const handle = setTimeout(callback, delayMs);
  return () => clearTimeout(handle);
}

function sameFittedSize(a: FittedSize | null, b: FittedSize | null): boolean {
  if (a === b) return true;
  return a !== null && b !== null && a.width === b.width && a.height === b.height;
}

export function sameToastView(a: ToastView, b: ToastView): boolean {
  if (a.kind !== b.kind) return false;
  switch (a.kind) {
    case "hidden":
      return true;
    case "shown":
      return (
        b.kind === "shown" &&
        a.toastId === b.toastId &&
        a.undoPending === b.undoPending &&
        a.sendFailed === b.sendFailed &&
        sameFittedSize(a.fittedSize, b.fittedSize)
      );
    case "undone":
      return b.kind === "undone" && a.toastId === b.toastId && a.leaving === b.leaving;
    case "failed":
      return (
        b.kind === "failed" &&
        a.toastId === b.toastId &&
        a.category === b.category &&
        a.openPending === b.openPending &&
        a.sendFailed === b.sendFailed
      );
  }
}

export function sameRetainedViews(a: readonly RetainedView[], b: readonly RetainedView[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    const left = a[i];
    const right = b[i];
    if (left.kind !== right.kind || left.toastId !== right.toastId) return false;
    if (
      left.kind === "failed" &&
      right.kind === "failed" &&
      (left.category !== right.category ||
        left.openPending !== right.openPending ||
        left.sendFailed !== right.sendFailed)
    ) {
      return false;
    }
  }
  return true;
}
