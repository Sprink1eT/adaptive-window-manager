import { describe, expect, it, vi } from "vitest";
import type { Evaluate, Suggestion } from "./comfort";
import { simulator, type Action } from "./model";

// 这里只检查网页的状态变化。真实 Rust 输入输出另由 scripts/preview-comfort.test.mjs 覆盖。
const resize: Suggestion = { kind: "resize", frame: { x: 100, y: 120, width: 905, height: 610 } };
function example() {
  const evaluate = vi.fn<Evaluate>(() => resize);
  const { initial, simulate } = simulator(evaluate);
  const run = (...events: Action[]) => events.reduce(simulate, initial);
  return { run, simulate, initial, evaluate };
}

describe("交互预览的模拟窗口", () => {
  it("未认可或暂停时不自动改窗，手动试调不扩大认可范围", () => {
    const { run, simulate } = example();
    const notes = run({ type: "switch", id: "notes" }, { type: "reopen" });
    expect(notes.result).toBe("unapproved");
    const trial = simulate(notes, { type: "fit" });
    expect(trial.windows.notes.applied).toEqual(resize);
    expect(trial.windows.notes.approval).toBeNull();
    const paused = run({ type: "pause" }, { type: "reopen" });
    expect(paused.result).toBe("paused");
    expect(simulate(paused, { type: "fit" }).result).toBe("manual");
  });

  it("重试按当前框重算，保持、暂停、停用和切换均保留各自的撤销", () => {
    const { run, simulate, evaluate } = example();
    const reopened = run({ type: "reopen" });
    evaluate.mockImplementationOnce((_, frame) => ({ kind: "keep", frame }));
    const kept = simulate(reopened, { type: "fit" });
    expect(evaluate).toHaveBeenLastCalledWith(kept.area, resize.frame);
    expect(kept.result).toBe("keep");
    const returned = [
      { type: "pause" }, { type: "toggle", id: "album" },
      { type: "switch", id: "notes" }, { type: "fit" }, { type: "switch", id: "album" },
    ] as const;
    const undo = simulate(returned.reduce(simulate, kept), { type: "undo" });
    expect(undo.result).toBe("undo");
    expect(undo.windows.album.applied).toBeNull();
    expect(undo.windows.notes.applied).toEqual(resize);
  });

  it("认可只针对未来重开，重开不沿用旧窗的撤销", () => {
    const { run, simulate } = example();
    const approved = run({ type: "switch", id: "notes" }, { type: "approve", id: "notes" });
    expect(approved.windows.notes.applied).toBeNull();
    expect(simulate(approved, { type: "reopen" }).result).toBe("auto");
    const closed = run({ type: "fit" }, { type: "pause" }, { type: "reopen" });
    expect(simulate(closed, { type: "undo" })).toBe(closed);
  });

  it.each([{ scale: 125 }, { width: 1920 }, { height: 1000 }])("改变 %o 后等重新认可，开关不覆盖原记录", change => {
    const { run, initial, simulate } = example();
    const area = { ...initial.area, ...change };
    const stale = run({ type: "fit" }, { type: "display", area },
      { type: "toggle", id: "album" }, { type: "toggle", id: "album" }, { type: "reopen" });
    expect(stale.result).toBe("changed");
    expect(stale.windows.album.applied).toBeNull();
    expect(stale.windows.album.approval).toEqual(initial.windows.album.approval);
    const renewed = simulate(stale, { type: "approve", id: "album" });
    expect(simulate(renewed, { type: "reopen" }).result).toBe("auto");
    expect(renewed.windows.files.approval).toEqual(initial.windows.files.approval);
  });

  it("重开只核准显示条件和建议宽高，不套用旧建议的位置或尺寸", () => {
    const { run, evaluate } = example();
    const moved = { ...resize, frame: { ...resize.frame, x: 53 } };
    evaluate.mockReturnValueOnce(moved);
    expect(run({ type: "reopen" }).windows.album.applied).toEqual(moved);
    evaluate.mockReturnValueOnce({ ...resize, frame: { ...resize.frame, width: 904 } });
    expect(run({ type: "reopen" }).result).toBe("changed");
    evaluate.mockReturnValueOnce(null);
    expect(run({ type: "reopen" }).windows.album.applied).toBeNull();
  });
});
