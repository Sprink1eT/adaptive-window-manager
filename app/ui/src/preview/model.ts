import type { Area, Evaluate, Frame, Size, Suggestion } from "./comfort";

// 只有起点取自虚构样本。形态与应用无关，目标始终由当前工作区和外框重新计算。
export const screens = {
  横屏: { width: 1600, height: 900 },
  宽屏: { width: 2560, height: 1080 },
  竖屏: { width: 970, height: 1860 },
  方屏: { width: 1200, height: 1200 },
};
const forms = {
  小窗: [410, 186, 702, 474],
  靠右下: [620, 225, 920, 620],
  居中: [318, 134, 964, 632],
  贴顶: [318, 0, 964, 632],
  接近全屏: [32, 32, 1536, 836],
  下方横窗: [62, 1115, 713, 399],
};
export type Form = keyof typeof forms;
export const formNames = Object.keys(forms) as Form[];
export const samples = {
  album: { title: "相册", color: "ocean", form: "小窗" },
  notes: { title: "笔记", color: "sand", form: "靠右下" },
  files: { title: "文件", color: "mint", form: "居中" },
} as const;
export type AppId = keyof typeof samples;
export const apps = Object.keys(samples) as AppId[];
export type Feedback = "一笔轻勾" | "这样就好";
type Result = "initial" | "manual" | "auto" | "keep" | "undo" | "paused" | "unapproved" | "changed" | "unknown";
type Approval = { area: Area; size: Size; enabled: boolean };
type SampleWindow = {
  form: Form | "自定义";
  opening: Frame;
  proposal: Suggestion | null;
  applied: Suggestion | null;
  approval: Approval | null;
};
export interface Scene {
  area: Area;
  active: AppId;
  windows: Record<AppId, SampleWindow>;
  paused: boolean;
  result: Result;
  serial: number;
}

export type Action =
  | { type: "switch" | "approve" | "toggle"; id: AppId }
  | { type: "display"; area: Area }
  | { type: "form"; form: Form }
  | { type: "edit"; frame: Frame }
  | { type: "pause" | "reopen" | "fit" | "undo" };

function preset(area: Area, form: Form): Frame {
  const [x, y, width, height] = forms[form];
  const base = form === "下方横窗" ? screens.竖屏 : screens.横屏;
  const across = (n: number) => Math.round(n * area.width / base.width);
  const down = (n: number) => Math.round(n * area.height / base.height);
  return { x: across(x), y: down(y), width: across(width), height: down(height) };
}

function inside(area: Area, frame: Frame): Frame {
  const width = Math.min(frame.width, area.width);
  const height = Math.min(frame.height, area.height);
  return { x: Math.min(frame.x, area.width - width), y: Math.min(frame.y, area.height - height), width, height };
}

function sameSize(a: Size, b: Size) {
  return a.width === b.width && a.height === b.height;
}

function approve(area: Area, { width, height }: Size): Approval {
  return { area, size: { width, height }, enabled: true };
}

// 模拟授权只认可一个建议宽高和一组显示条件，不保存位置，也不把认可值当作目标。
export function matches(approval: Approval, area: Area, goal: Size) {
  return sameSize(approval.size, goal) && sameSize(approval.area, area) && approval.area.scale === area.scale;
}

export function simulator(evaluate: Evaluate) {
  const area = { ...screens.横屏, scale: 100 };
  const sample = (id: AppId): SampleWindow => {
    const form = samples[id].form;
    const opening = preset(area, form);
    const proposal = evaluate(area, opening);
    const approval = id !== "notes" && proposal ? approve(area, proposal.frame) : null;
    return { form, opening, proposal, applied: null, approval };
  };
  const initial: Scene = {
    area, active: "album", serial: 0, result: "initial", paused: false,
    windows: { album: sample("album"), notes: sample("notes"), files: sample("files") },
  };

  function simulate(s: Scene, action: Action): Scene {
    const id = "id" in action ? action.id : s.active;
    const window = s.windows[id];
    const { opening, applied, approval, proposal } = window;
    const next: Scene = { ...s, serial: s.serial + 1, result: "initial" };
    const update = (change: Partial<SampleWindow>, result: Result = "initial"): Scene =>
      ({ ...next, result, windows: { ...s.windows, [id]: { ...window, ...change } } });
    switch (action.type) {
      case "switch":
        return { ...next, active: id };
      case "approve":
        return proposal ? update({ approval: approve(s.area, proposal.frame) }) : s;
      case "toggle":
        return approval ? update({ approval: { ...approval, enabled: !approval.enabled } }) : s;
      case "pause":
        return { ...next, paused: !s.paused };
      case "display": {
        const area = action.area;
        if (sameSize(area, s.area) && area.scale === s.area.scale) return s;
        // 工作区属于整块模拟屏。换屏后各应用保留原认可范围，旧屏上的撤销不再有效。
        const windows = { ...s.windows };
        for (const app of apps) {
          const old = windows[app];
          const opening = old.form === "自定义" ? inside(area, old.opening) : preset(area, old.form);
          windows[app] = { ...old, opening, proposal: evaluate(area, opening), applied: null };
        }
        return { ...next, area, windows };
      }
      case "form":
      case "edit": {
        const form = action.type === "form" ? action.form : "自定义";
        const frame = action.type === "form" ? preset(s.area, action.form) : inside(s.area, action.frame);
        return update({ form, opening: frame, proposal: evaluate(s.area, frame), applied: null });
      }
      case "reopen":
      case "fit": {
        const automatic = action.type === "reopen";
        // 新实例从打开时的外框重算，不继承旧实例的撤销。手动再试则使用当前外框。
        const prior = automatic ? null : applied;
        if (automatic && s.paused) return update({ applied: null }, "paused");
        if (automatic && !approval?.enabled) return update({ applied: null }, "unapproved");
        const goal = evaluate(s.area, prior?.frame ?? opening);
        if (!goal) return update({ applied: prior }, "unknown");
        if (automatic && approval && !matches(approval, s.area, goal.frame)) {
          return update({ applied: null }, "changed");
        }
        if (goal.kind === "keep") return update({ applied: prior }, "keep");
        return update({ applied: goal }, automatic ? "auto" : "manual");
      }
      case "undo":
        return applied ? update({ applied: null }, "undo") : s;
    }
  }
  return { initial, simulate };
}

export function message(s: Scene) {
  const { applied, approval } = s.windows[s.active];
  switch (s.result) {
    case "manual": return applied?.kind === "move" ? "仅移动，宽高不变" : "已试调大小，可撤销";
    case "auto": return applied?.kind === "move" ? "已自动移动，宽高不变" : "已自动调整大小，可撤销";
    case "keep": return applied ? "保留原样，仍可撤销上次调整" : "暂时保留原样";
    case "undo": return "已恢复到调整前";
    case "paused": return "自动调整已暂停，仍可手动试调";
    case "unapproved": return "未开启自动调整，保留打开时的样子";
    case "changed": return "建议尺寸或显示条件已变，保留原样";
    case "unknown": return "暂时无法判断，保留原样";
    case "initial":
      if (s.paused) return "自动调整已暂停，仍可手动试调";
      if (applied) return "已调整，重新打开窗口前可撤销";
      if (!approval?.enabled) return "仅手动试调，可在应用管理中开启自动调整";
      return "试调大小和位置，或模拟重新打开";
  }
}
