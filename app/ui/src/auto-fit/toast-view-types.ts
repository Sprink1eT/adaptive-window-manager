import type { AutoFitFailureCategory, AutoFitToastHold, FittedSize } from "../ipc/m3a-auto-fit-shapes";

/**
 * 画倒计时条所需的不随时间变化的数据（#214）：签发寿命、截止与本次暂停。
 * 只有快照带 lifetimeMs 时才有；视图按 toastCountdown 在渲染时算比例。
 */
export interface CountdownSource {
  lifetimeMs: number;
  expiresAtMs: number;
  hold: AutoFitToastHold | null;
}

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
