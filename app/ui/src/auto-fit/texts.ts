// 撤销提示与常规页的文案（ADR 0010 第 5、6 节）：先说结果再给数字，出错不带数字。
// 提示里绝不出现应用名、图标、窗口位置或身份（#174 契约禁用字段，ADR 0005）。
import type { AutoFitFailureCategory, AutoFitSnapshot } from "../ipc/m3a-auto-fit-shapes";

export const TOAST_TEXT = {
  fitted: "已适配",
  undo: "撤销",
  undone: "已撤销",
  /** 叠放里被新一轮取代的较早提示（ADR 0011 第 3 节），不带撤销。 */
  superseded: "已有新的适配",
  openMain: "打开适窗",
  /** 用户点的命令没能发到后端（不是撤销本身失败）。 */
  undoNotSent: "没能撤销，可以再试一次",
  openMainNotSent: "没能打开适窗，可以再试一次",
  /** 每张卡上 × 的可访问名称（#214）。 */
  close: "关闭这条提示",
} as const;

/** 失败提示文字，按契约 failureCategory 四类（ADR 0010 第 6 节表格）。 */
export const FAILURE_TEXT: Record<AutoFitFailureCategory, string> = {
  window_closed: "窗口已经关了，没法撤销",
  blocked_by_system: "系统不让适窗移动这个窗口，它可能以管理员身份运行",
  moved_by_user: "你已经挪过这个窗口，就不再改回去了",
  unknown: "没能撤销，窗口现在的状态和预期不一样",
};

/** 读数签里的尺寸：“1280 × 900”（乘号两侧各一个空格）。 */
export function sizeReadout(width: number, height: number): string {
  return `${width} × ${height}`;
}

/** 常规页的自动适配状态（只读）。前端只渲染快照实际值，绝不硬编码默认。 */
export type AutoFitStatus = "on" | "off" | "paused" | "off-paused" | "unavailable" | "unknown";

export function autoFitStatus(snapshot: AutoFitSnapshot | null, available: boolean): AutoFitStatus {
  if (!available) {
    return "unavailable";
  }
  if (snapshot === null) {
    return "unknown";
  }
  if (!snapshot.switchEnabled) {
    // 两者皆关：以开关关闭为主，暂停仍要可辨识（契约组合态表）。
    return snapshot.paused ? "off-paused" : "off";
  }
  return snapshot.paused ? "paused" : "on";
}

export const STATUS_TEXT: Record<AutoFitStatus, { title: string; detail: string }> = {
  on: { title: "自动适配：开", detail: "新打开的窗口会自动调到合适的大小，已有窗口不受影响。" },
  off: { title: "自动适配：已关闭", detail: "新窗口保持原样。" },
  paused: { title: "自动适配：已暂停", detail: "开关仍开启，暂停结束后对新窗口恢复适配。" },
  "off-paused": { title: "自动适配：已关闭", detail: "同时处于暂停中；暂停结束也不会自动打开开关。" },
  unavailable: { title: "暂时读不到自动适配状态", detail: "适窗后台暂时没有回应，开关状态以托盘菜单为准。" },
  unknown: { title: "正在读取自动适配状态", detail: "" },
};

/** 开关在哪里切换：M3a 只在托盘切换，常规页的写入留到 M5。 */
export const STATUS_HINT = "在任务栏托盘的适窗菜单里打开、关闭或暂停。";

export const UNDO_PANEL_TEXT = {
  heading: "撤销没能完成",
  body: "上一次撤销没有把窗口恢复原位。可以再试一次，或者放弃这次撤销。",
  restoringHeading: "正在撤销",
  restoringBody: "窗口正在恢复原位，完成后这里会自动收起。",
  retry: "重试",
  abandon: "放弃",
  failedAction: "操作没有成功，请稍后再试。",
} as const;
