import { describe, expect, it } from "vitest";
import { initial, simulate, type Action } from "./model";

const run = (...events: Action[]) => events.reduce(simulate, initial);

describe("交互预览的模拟窗口", () => {
  it("未授权和暂停时新开不动，允许手动试调且不自动授权", () => {
    const notes = run({ type: "switch", id: "notes" }, { type: "reopen" });
    expect(notes.result).toBe("unapproved");
    const trial = simulate(notes, { type: "fit" });
    expect(trial.fitted.notes).toBe(true);
    expect(trial.approved.notes).toBe(false);
    const paused = run({ type: "pause" }, { type: "reopen" });
    expect(paused.result).toBe("paused");
    expect(simulate(paused, { type: "fit" }).result).toBe("manual");
  });

  it("保持、暂停和取消授权都不撤回已调窗口，切换回来可撤销", () => {
    const s = run({ type: "reopen" }, { type: "fit" });
    expect(s.result).toBe("keep");
    const returned = [
      { type: "pause" }, { type: "approve", id: "album" },
      { type: "switch", id: "notes" }, { type: "fit" }, { type: "switch", id: "album" },
    ] as const;
    const undo = simulate(returned.reduce(simulate, s), { type: "undo" });
    expect(undo.result).toBe("undo");
    expect(undo.fitted).toEqual({ album: false, notes: true, files: false });
  });

  it("开关不改当前窗口，重开后不继承上一窗口的撤销", () => {
    const s = run({ type: "switch", id: "notes" }, { type: "approve", id: "notes" });
    expect(s.fitted.notes).toBe(false);
    expect(simulate(s, { type: "reopen" }).result).toBe("auto");
    const closed = run({ type: "fit" }, { type: "pause" }, { type: "reopen" });
    expect(simulate(closed, { type: "undo" })).toBe(closed);
  });

  it("合适的窗口没有可撤销的动作", () => {
    const files = run({ type: "switch", id: "files" }, { type: "reopen" });
    expect(files.result).toBe("keep");
    expect(files.fitted.files).toBe(false);
  });
});
