// 这是界面所需的演示状态，不是新的 IPC 契约。每个样本的目标矩形都预先给定。
export const samples = {
  album: { title: "相册", color: "ocean", before: [410, 186, 702, 474], after: [296, 120, 1008, 660] },
  notes: { title: "笔记", color: "sand", before: [222, 192, 1170, 470], after: [390, 114, 820, 672] },
  files: { title: "文件", color: "mint", before: [318, 134, 964, 632], after: [318, 134, 964, 632] },
} as const;
export type AppId = keyof typeof samples;
export const apps = Object.keys(samples) as AppId[];
export type Feedback = "一笔轻勾" | "这样就好";
type Result = "initial" | "manual" | "auto" | "keep" | "undo" | "paused" | "unapproved";
export interface Scene {
  active: AppId;
  approved: Record<AppId, boolean>;
  paused: boolean;
  fitted: Record<AppId, boolean>;
  result: Result;
  serial: number;
}
export const initial: Scene = {
  active: "album",
  approved: { album: true, notes: false, files: true },
  paused: false,
  fitted: { album: false, notes: false, files: false },
  result: "initial", serial: 0,
};

export type Action =
  | { type: "switch"; id: AppId }
  | { type: "approve"; id: AppId }
  | { type: "pause" | "reopen" | "fit" | "undo" };

function needsFit(id: AppId) {
  const { before, after } = samples[id];
  return before.some((value, index) => value !== after[index]);
}

export function simulate(s: Scene, action: Action): Scene {
  const id = s.active;
  const next = { ...s, serial: s.serial + 1 };
  const frame = (result: Result, fitted = false): Scene =>
    ({ ...next, result, fitted: { ...s.fitted, [id]: fitted } });
  switch (action.type) {
    case "switch":
      return { ...next, active: action.id, result: "initial" };
    case "approve":
      return { ...next, approved: { ...s.approved, [action.id]: !s.approved[action.id] }, result: "initial" };
    case "pause":
      return { ...next, paused: !s.paused, result: "initial" };
    case "reopen":
      // 模拟新实例，先丢弃旧实例的撤销资格，再检查授权和暂停。
      if (s.paused) return frame("paused");
      if (!s.approved[id]) return frame("unapproved");
      return needsFit(id) ? frame("auto", true) : frame("keep");
    case "fit":
      return s.fitted[id] || !needsFit(id) ? { ...next, result: "keep" } : frame("manual", true);
    case "undo":
      return s.fitted[id] ? frame("undo") : s;
  }
}

export function message(s: Scene) {
  switch (s.result) {
    case "manual": return "已试调，重新打开窗口前可撤销";
    case "auto": return "已自动调整，重新打开窗口前可撤销";
    case "keep": return "这样就好，保留当前布局";
    case "undo": return "已恢复到调整前";
    case "paused": return "自动调整已暂停，仍可手动试调";
    case "unapproved": return "未允许自动调整，保留打开时的布局";
    case "initial":
      if (s.paused) return "自动调整已暂停，仍可手动试调";
      if (s.fitted[s.active]) return "已调整，重新打开窗口前可撤销";
      if (!s.approved[s.active]) return "仅手动试调，可在应用管理中开启自动调整";
      return !needsFit(s.active) ? "试调一下，看看是否需要改变" : "试调大小和位置，或模拟重新打开";
  }
}
